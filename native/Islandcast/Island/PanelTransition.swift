import Foundation

struct PanelTransition {
    // Critically damped zero-bounce spring normalized to [0, 1] over the contract duration.
    private static let damping = 6.0
    private static let normalization = 1.0 - (1.0 + damping) * exp(-damping)

    let source: CGRect
    let destination: CGRect
    let start: TimeInterval
    let duration: TimeInterval

    static func forMovement(
        from source: CGRect, to destination: CGRect, at start: TimeInterval,
        expanded: Bool, animated: Bool, showsAnimations: Bool, reduceMotion: Bool
    ) -> Self? {
        guard animated, showsAnimations, !reduceMotion, source != destination else { return nil }
        let duration = expanded && destination.height >= source.height ? RoleTokens.islandGrow : RoleTokens.islandShrink
        return Self(source: source, destination: destination, start: start, duration: duration)
    }

    static func progress(for fraction: Double) -> Double {
        let clamped = min(1, max(0, fraction))
        guard clamped > 0 else { return 0 }
        guard clamped < 1 else { return 1 }
        let raw = 1.0 - (1.0 + damping * clamped) * exp(-damping * clamped)
        return min(1, max(0, raw / normalization))
    }

    func frame(at time: TimeInterval) -> CGRect {
        guard duration > 0 else { return destination }
        let step = Self.progress(for: (time - start) / duration)
        func mix(_ from: CGFloat, _ to: CGFloat) -> CGFloat { from + (to - from) * step }
        return CGRect(x: mix(source.minX, destination.minX), y: mix(source.minY, destination.minY),
                      width: mix(source.width, destination.width), height: mix(source.height, destination.height))
    }

    func finished(at time: TimeInterval) -> Bool { time >= start + duration }
}
