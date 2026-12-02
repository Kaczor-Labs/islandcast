// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Ported from Vorssaint Utils, Sources/Vorssaint/Services/QuickTools/ScreenshotCaptureEngine.swift
// (89d2626 and 1dca3339), via Islandcast's crates/mac/src/capture/screen.rs.

import CIslandcast
import CoreGraphics
import Foundation
import ScreenCaptureKit

enum CaptureFailure: LocalizedError {
    case denied, microphoneDenied, unavailable, windowUnavailable, image, oldSystem

    var errorDescription: String? {
        switch self {
        case .denied: "Allow Screen Recording for Islandcast in System Settings and try again."
        case .microphoneDenied: "Allow microphone access for Islandcast in System Settings and try again."
        case .unavailable: "The capture target is unavailable."
        case .windowUnavailable: "That window could not be captured. Choose another window or area."
        case .image: "The screenshot could not be processed."
        case .oldSystem: "Recording needs macOS 15 or later."
        }
    }
}

struct CaptureFrame: Sendable {
    let image: CGImage
    let scale: Double

    var width: Int { image.width }
    var height: Int { image.height }

    func cropped(to rect: CGRect) throws -> CaptureFrame {
        guard let cropped = image.cropping(to: rect) else { throw CaptureFailure.image }
        return CaptureFrame(image: cropped, scale: scale)
    }

    func rgba() throws -> Data {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
              ), let data = context.data else { throw CaptureFailure.image }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        Self.unpremultiply(data.assumingMemoryBound(to: UInt8.self), pixels: width * height)
        return Data(bytes: data, count: width * height * 4)
    }

    static func unpremultiply(_ bytes: UnsafeMutablePointer<UInt8>, pixels: Int) {
        for pixel in 0..<pixels {
            let rgba = bytes.advanced(by: pixel * 4)
            let alpha = Int(rgba[3])
            if alpha > 0 && alpha < 255 {
                for channel in 0..<3 {
                    rgba[channel] = UInt8(clamping: (Int(rgba[channel]) * 255 + alpha / 2) / alpha)
                }
            }
        }
    }

    static func makeImage(_ bytes: Data, width: Int, height: Int) -> CGImage? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let provider = CGDataProvider(data: bytes as CFData) else { return nil }
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
            space: space, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .relativeColorimetric
        )
    }

    func matches(_ frame: CGRect) -> Bool {
        abs(Double(width) - frame.width * scale) <= 1 && abs(Double(height) - frame.height * scale) <= 1
    }
}

struct CaptureExclusions: Sendable {
    let privateWindows: Set<CGWindowID>
    let host: pid_t
    let shareHost: Bool

    func contains(id: CGWindowID, owner: pid_t, shared: Bool = true) -> Bool {
        privateWindows.contains(id) || (owner == host && (!shareHost || !shared))
    }

    func filter(_ windows: [SCWindow]) -> [SCWindow] {
        windows.filter { contains(id: $0.windowID, owner: $0.owningApplication?.processID ?? 0) }
    }
}

struct CaptureWindow: Sendable {
    let id: CGWindowID
    let frame: CGRect
    var still: CaptureFrame?
}

struct CaptureDisplay: Sendable {
    let id: CGDirectDisplayID
    let frame: CGRect
    let still: CaptureFrame?

    func crop(from start: CGPoint, to end: CGPoint) throws -> CGRect? {
        let scale = CGDisplayPixelsWide(id)
        let width = still?.width ?? (scale > 0 ? scale : Int(frame.width))
        let height = still?.height ?? Int((Double(width) * frame.height / frame.width).rounded())
        return try Self.crop(frame: frame, width: width, height: height, from: start, to: end)
    }

    static func crop(frame: CGRect, width: Int, height: Int, from start: CGPoint, to end: CGPoint) throws -> CGRect? {
        var result = ic_capture_crop_rect()
        let display = ic_rect(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height)
        let status = ic_capture_crop(display, UInt32(clamping: width), UInt32(clamping: height),
                                     start.x, start.y, end.x, end.y, &result)
        guard status == IC_OK else { throw CaptureFailure.unavailable }
        guard result.width != 0 else { return nil }
        return CGRect(x: Int(result.x), y: Int(result.y), width: Int(result.width), height: Int(result.height))
    }
}

enum CaptureAcquisition {
    static func screen(at pointer: CGPoint, excluding exclusions: CaptureExclusions) async throws -> CaptureFrame {
        let content = try await shareable()
        guard let display = content.displays.first(where: { $0.frame.contains(pointer) }) else {
            throw CaptureFailure.unavailable
        }
        let filter = SCContentFilter(display: display, excludingWindows: exclusions.filter(content.windows))
        return try await screenshot(filter, bounds: display.frame, nativeDisplay: true)
    }

    static func freeze(excluding exclusions: CaptureExclusions) async throws -> ([CaptureDisplay], [CaptureWindow]) {
        let capture = Task.detached(priority: .userInitiated) { try await freezeDisplays(excluding: exclusions) }
        return try await withTaskCancellationHandler {
            try await capture.value
        } onCancel: {
            capture.cancel()
        }
    }

    private static func freezeDisplays(excluding exclusions: CaptureExclusions) async throws -> ([CaptureDisplay], [CaptureWindow]) {
        let content = try await shareable()
        let ordered = content.displays.sorted { lhs, rhs in
            lhs.displayID == CGMainDisplayID() && rhs.displayID != CGMainDisplayID()
        }
        var captures: [CaptureDisplay] = []
        let excluded = exclusions.filter(content.windows)
        for display in ordered {
            try Task.checkCancellation()
            let filter = SCContentFilter(display: display, excludingWindows: excluded)
            let still = try await screenshot(filter, bounds: display.frame, nativeDisplay: true)
            captures.append(CaptureDisplay(id: display.displayID, frame: display.frame, still: still))
        }
        guard !captures.isEmpty else { throw CaptureFailure.unavailable }
        let windows = frontToBack(excluding: exclusions)
        let current = try await shareable()
        let sources = Dictionary(current.windows.map { ($0.windowID, $0) }, uniquingKeysWith: { first, _ in first })
        var frozen: [CaptureWindow] = []
        for var window in windows {
            try Task.checkCancellation()
            if let source = sources[window.id] {
                window.still = await windowStill(window, source: source, displays: ordered, excluding: exclusions)
            }
            frozen.append(window)
        }
        return (captures, frozen)
    }

    static func shareable() async throws -> SCShareableContent {
        try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
    }

    static func frontToBack(excluding exclusions: CaptureExclusions) -> [CaptureWindow] {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                kCGNullWindowID) as? [[String: Any]] ?? []
        return windows.compactMap { window in
            guard let id = window[kCGWindowNumber as String] as? CGWindowID,
                  let owner = window[kCGWindowOwnerPID as String] as? pid_t,
                  let raw = window[kCGWindowBounds as String] as? [String: Any],
                  let frame = CGRect(dictionaryRepresentation: raw as CFDictionary),
                  window[kCGWindowLayer as String] as? Int == 0,
                  (window[kCGWindowAlpha as String] as? Double ?? 0) > 0.01,
                  frame.width >= 40, frame.height >= 40 else { return nil }
            let shared = window[kCGWindowSharingState as String] as? Int != 0
            guard !exclusions.contains(id: id, owner: owner, shared: shared) else { return nil }
            return CaptureWindow(id: id, frame: frame)
        }
    }

    private static func windowStill(
        _ window: CaptureWindow, source: SCWindow, displays: [SCDisplay], excluding exclusions: CaptureExclusions
    ) async -> CaptureFrame? {
        let initial = source.frame
        let overlapping = displays.filter { $0.frame.intersects(window.frame) }
        if overlapping.count == 1, let display = overlapping.first, display.frame.contains(window.frame),
           stable(initial, window.frame) {
            let filter = SCContentFilter(display: display, including: [source])
            if let captured = try? await screenshot(filter, bounds: display.frame),
               let region = try? CaptureDisplay.crop(frame: display.frame, width: captured.width,
                   height: captured.height, from: window.frame.origin,
                   to: CGPoint(x: window.frame.maxX, y: window.frame.maxY)),
               let fresh = frontToBack(excluding: exclusions).first(where: { $0.id == window.id }),
               stable(fresh.frame, window.frame),
               let cropped = try? composited(captured, region: region), cropped.matches(window.frame) {
                return cropped
            }
        }
        let filter = SCContentFilter(desktopIndependentWindow: source)
        guard let captured = try? await screenshot(filter, bounds: initial, isolated: true),
              captured.matches(window.frame) else { return nil }
        return captured
    }

    private static func composited(_ capture: CaptureFrame, region: CGRect) throws -> CaptureFrame {
        let placed = try capture.cropped(to: region)
        let packed = try capture.cropped(to: CGRect(origin: .zero, size: region.size))
        let placedAlpha = try alpha(placed)
        let packedAlpha = region.origin == .zero ? 0 : try alpha(packed)
        guard max(placedAlpha, packedAlpha) > 0 else { throw CaptureFailure.windowUnavailable }
        return packedAlpha > placedAlpha ? packed : placed
    }

    private static func alpha(_ capture: CaptureFrame) throws -> UInt64 {
        let rgba = try capture.rgba()
        return stride(from: 3, to: rgba.count, by: 4).reduce(0) { $0 + UInt64(rgba[$1]) }
    }

    private static func stable(_ a: CGRect, _ b: CGRect) -> Bool {
        zip([a.minX, a.minY, a.width, a.height], [b.minX, b.minY, b.width, b.height])
            .allSatisfy { abs($0 - $1) <= 0.5 }
    }

    private static func screenshot(
        _ filter: SCContentFilter, bounds: CGRect, nativeDisplay: Bool = false, isolated: Bool = false
    ) async throws -> CaptureFrame {
        if #available(macOS 26, *), nativeDisplay {
            let config = SCScreenshotConfiguration()
            config.showsCursor = false
            config.ignoreShadows = true
            config.dynamicRange = .sdr
            let output = try await SCScreenshotManager.captureScreenshot(contentFilter: filter, configuration: config)
            guard let image = output.sdrImage else { throw CaptureFailure.image }
            return CaptureFrame(image: image, scale: Double(image.width) / bounds.width)
        }
        let scale = Double(filter.pointPixelScale)
        let config = SCStreamConfiguration()
        config.width = max(1, Int((bounds.width * scale).rounded()))
        config.height = max(1, Int((bounds.height * scale).rounded()))
        config.showsCursor = false
        config.ignoreShadowsDisplay = true
        if isolated {
            config.captureResolution = .best
            config.ignoreShadowsSingleWindow = true
            config.ignoreGlobalClipSingleWindow = true
        }
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        return CaptureFrame(image: image, scale: scale)
    }
}
