import Foundation

struct PanelTransition {
    static let stiffness = 8.5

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

    /// Critically damped unit-step response, normalised to reach exactly 1 at the end: no overshoot, no bounce.
    static func curve(_ fraction: Double) -> Double {
        let u = min(1, max(0, fraction))
        let k = stiffness
        let raw = 1 - (1 + k * u) * exp(-k * u)
        return min(1, raw / (1 - (1 + k) * exp(-k)))
    }

    func frame(at time: TimeInterval) -> CGRect {
        guard duration > 0 else { return destination }
        let step = Self.curve((time - start) / duration)
        func mix(_ from: CGFloat, _ to: CGFloat) -> CGFloat { from + (to - from) * step }
        return CGRect(x: mix(source.minX, destination.minX), y: mix(source.minY, destination.minY),
                      width: mix(source.width, destination.width), height: mix(source.height, destination.height))
    }

    func finished(at time: TimeInterval) -> Bool { time >= start + duration }
}
