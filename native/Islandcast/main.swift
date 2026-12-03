import AppKit
import Darwin

switch CommandLine.arguments.dropFirst().first {
case "push":
    exit(PushClient.run())
case "--worker":
    exit(WorkerEntry.run())
default:
    break
}

let application = NSApplication.shared
let island = Island()
application.delegate = island
application.run()
