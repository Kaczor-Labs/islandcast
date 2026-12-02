import AppKit
import Darwin

switch CommandLine.arguments.dropFirst().first {
case "push":
    exit(PushClient.run())
case "--text-worker":
    exit(TextWorker.main())
case "--worker":
    // The inherited worker protocol is introduced in #203.
    writeError("islandcast --worker: no worker protocol is available")
    exit(2)
default:
    break
}

let application = NSApplication.shared
let island = Island()
application.delegate = island
application.run()
