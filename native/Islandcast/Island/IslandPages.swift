import AppKit
import SwiftUI

enum IslandPage: String {
    case usage = "AI Usage"
    case monitor = "System Monitor"
    case music = "Now Playing"
    case day = "Day"
    case timer = "Timer"
    case alarms = "Alarms"
    case waiting = "Waiting"
}

@MainActor
final class IslandPages {
    private struct Commands: Equatable, Encodable {
        let timer: Bool
        let timer_active: Bool
        let alarm: Bool
        let alarm_full: Bool
        let day: Bool
        let system_monitor: Bool
        let music: Bool
        let capture_recording: Bool
        let capture_recording_active: Bool
        let capture_capturing: Bool
    }

    let usage: UsagePage
    let monitor: MonitorPage
    let music: MusicPage
    let day: DayPage
    let timer: TimerPage
    let alarms: AlarmPage
    let notices: SystemNotices
    private let preferences: Preferences
    private let launcher: Launcher
    private var current: IslandPage?
    private var wakeObserver: (any NSObjectProtocol)?
    private var commands: Commands?
    private(set) var monitorEnabled = false

    var present: (IslandPage) -> Void = { _ in }
    var captureFlags: () -> (recording: Bool, recordingActive: Bool, capturing: Bool) = { (false, false, false) }

    init(core: NativeCore, preferences: Preferences, launcher: Launcher, usage: UsagePage? = nil,
         monitor: MonitorPage? = nil, music: MusicPage? = nil, day: DayPage? = nil, timer: TimerPage? = nil,
         alarms: AlarmPage? = nil) {
        self.preferences = preferences
        self.launcher = launcher
        self.usage = usage ?? UsagePage(core: core)
        self.monitor = monitor ?? MonitorPage(core: core)
        self.music = music ?? MusicPage(core: core)
        self.day = day ?? DayPage(core: core)
        self.timer = timer ?? TimerPage(core: core)
        self.alarms = alarms ?? AlarmPage(core: core)
        notices = SystemNotices(core: core)
    }

    func start() {
        day.load()
        alarms.update("tick")
        configure()
        notices.start()
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification,
                object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.timer.update("tick")
                self?.alarms.update("tick")
                self?.day.read()
            }
        }
    }

    func stop() {
        select(nil)
        timer.stop()
        alarms.stop()
        music.setEnabled(false)
        notices.stop()
        if let wakeObserver { NSWorkspace.shared.notificationCenter.removeObserver(wakeObserver) }
        wakeObserver = nil
    }

    func configure() {
        timer.setEnabled(preferences.values["islandTimerEnabled"] as? Bool ?? true)
        monitorEnabled = preferences.values["systemMonitorEnabled"] as? Bool ?? false
        music.setEnabled(preferences.values["musicPlayerEnabled"] as? Bool ?? false)
        notices.configure(preferences.values["systemNotices"] as? [String: Any] ?? [:])
        updateCommands()
    }

    func canOpen(_ page: IslandPage) -> Bool {
        switch page {
        case .usage, .waiting: true
        case .monitor: monitorEnabled
        case .music: music.enabled
        case .day: day.enabled
        case .timer: timer.enabled
        case .alarms: alarms.enabled
        }
    }

    func select(_ page: IslandPage?) {
        guard page != current else { return }
        switch current {
        case .usage: usage.close()
        case .monitor: monitor.close()
        case .music: music.close()
        case .day: day.close()
        default: break
        }
        current = page
        switch page {
        case .usage: usage.open()
        case .monitor: monitor.open()
        case .music: music.open()
        case .day: day.open()
        default: break
        }
    }

    func alarmSettings(enabled: Bool, sound: Bool) {
        alarms.update("settings", ["enabled": enabled, "sound": sound])
        updateCommands()
    }

    func updateCommands() {
        let capture = captureFlags()
        let next = Commands(timer: timer.enabled, timer_active: timer.reply?.badge != nil,
                            alarm: alarms.enabled, alarm_full: alarms.reply?.full ?? false,
                            day: day.enabled, system_monitor: monitorEnabled, music: music.enabled,
                            capture_recording: capture.recording, capture_recording_active: capture.recordingActive,
                            capture_capturing: capture.capturing)
        guard next != commands, let data = try? JSONEncoder().encode(next),
              let fields = try? JSONSerialization.jsonObject(with: data) else { return }
        commands = next
        launcher.update("page_commands", ["pages": fields])
    }

    func run(_ id: String, query: String) {
        switch id {
        case "command:ai-usage": present(.usage)
        case "command:system-monitor": present(.monitor)
        case "day:open": present(.day)
        case "music:now-playing": present(.music)
        case "music:play-pause": launcher.close(); music.control("play_pause")
        case "alarm:open": present(.alarms)
        case "alarm:query":
            alarms.update("add_query", ["text": query])
            updateCommands()
            if alarms.reply?.full == true, alarms.reply?.error != nil { present(.alarms) }
            else if let error = alarms.reply?.error { launcher.error = error }
            else { launcher.close() }
        case "push:waiting": present(.waiting)
        case "downloads-extras:timer": present(.timer)
        case "timer:query":
            timer.update("start_query", text: query)
            if let error = timer.reply?.error { launcher.error = error } else { launcher.close() }
        case "downloads-extras:timer-5m", "downloads-extras:timer-10m",
             "downloads-extras:timer-15m", "downloads-extras:timer-25m":
            timer.update("start", text: String(id.split(separator: "-").last ?? ""))
            launcher.close()
        case "downloads-extras:timer-pause-resume": timer.update("toggle"); launcher.close()
        case "downloads-extras:timer-add-minute": timer.update("add_minute"); launcher.close()
        case "downloads-extras:timer-stop": timer.update("stop"); launcher.close()
        default: break
        }
    }
}

struct IslandPageView: View {
    let page: IslandPage
    let pages: IslandPages
    let back: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            IslandPageHeader(title: page.rawValue, back: back)
            ScrollView {
                Group {
                    switch page {
                    case .usage: UsagePageView(page: pages.usage)
                    case .monitor: MonitorPageView(page: pages.monitor)
                    case .music: MusicPageView(page: pages.music)
                    case .day: DayPageView(page: pages.day)
                    case .timer: TimerPageView(page: pages.timer)
                    case .alarms: AlarmPageView(page: pages.alarms)
                    case .waiting: EmptyView()
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.bottom, 12)
            }
        }
        .padding(.horizontal, 12)
        .onExitCommand(perform: back)
    }
}

struct IslandPageHeader: View {
    let title: String
    let back: () -> Void

    var body: some View {
        HStack {
            Button(action: back) { Image(systemName: "chevron.left") }
                .help("Back")
                .accessibilityLabel("Back")
            Text(title).font(.headline)
        }
        .frame(height: PanelLayout.searchHeight)
    }
}
