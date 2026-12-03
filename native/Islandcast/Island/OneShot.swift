import Foundation

@MainActor
final class OneShot {
    private var timer: DispatchSourceTimer?
    var pending: Bool { timer != nil }

    func schedule(after delay: TimeInterval?, _ action: @escaping @MainActor () -> Void) {
        cancel()
        guard let delay else { return }
        let source = DispatchSource.makeTimerSource(queue: .main)
        source.schedule(deadline: .now() + max(0, delay), leeway: .milliseconds(20))
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.cancel()
                action()
            }
        }
        timer = source
        source.activate()
    }

    func cancel() {
        timer?.cancel()
        timer = nil
    }
}
