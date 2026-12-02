import Foundation

struct PanelTransition {
    let source: CGRect
    let destination: CGRect
    let start: TimeInterval
    let duration: TimeInterval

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
