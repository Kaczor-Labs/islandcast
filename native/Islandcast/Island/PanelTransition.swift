import Foundation

struct PanelTransition {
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

    func frame(at time: TimeInterval) -> CGRect {
        guard duration > 0 else { return destination }
        let fraction = min(1, max(0, (time - start) / duration))
        let step = fraction * fraction * (3 - 2 * fraction)
        func mix(_ from: CGFloat, _ to: CGFloat) -> CGFloat { from + (to - from) * step }
        return CGRect(x: mix(source.minX, destination.minX), y: mix(source.minY, destination.minY),
                      width: mix(source.width, destination.width), height: mix(source.height, destination.height))
    }

    func finished(at time: TimeInterval) -> Bool { time >= start + duration }
}
