import Foundation

struct TextClock {
    private let date = Date()
    private let calendar = Calendar.current
    private let timeZone = TimeZone.current
    private let locale = Locale.current

    func format(_ request: [String: Any]) -> String {
        var date = self.date
        let fields: [String: Calendar.Component] = [
            "minute": .minute, "hour": .hour, "day": .day, "month": .month, "year": .year
        ]
        for offset in request["offsets"] as? [[String: Any]] ?? [] {
            if let name = offset["field"] as? String, let field = fields[name],
               let amount = offset["amount"] as? Int {
                date = calendar.date(byAdding: field, value: amount, to: date) ?? date
            }
        }
        let formatter = DateFormatter()
        formatter.locale = (request["locale"] as? String).map { Locale(identifier: $0) } ?? locale
        formatter.calendar = calendar
        formatter.timeZone = timeZone
        if let format = request["format"] as? String {
            formatter.dateFormat = format
        } else {
            switch request["part"] as? String {
            case "date": formatter.dateStyle = .medium
            case "time": formatter.timeStyle = .short
            case "date_time": formatter.dateStyle = .medium; formatter.timeStyle = .short
            case "weekday": formatter.dateFormat = "EEEE"
            default: break
            }
        }
        return formatter.string(from: date)
    }
}
