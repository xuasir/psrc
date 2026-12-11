import Foundation

extension Notification.Name {
    static let psTraceHistoryChanged = Notification.Name("com.xuasir.psrcc.trace.historyChanged")
}

enum PSTraceProfile: String, Codable, CaseIterable, Identifiable, Sendable {
    case off
    case production
    case dev

    var id: String { rawValue }

    var titleKey: String { "trace.profile." + rawValue }

}

enum PSTraceCategory: String, Codable, Sendable {
    case event
    case decision
    case state
    case snapshot
    case log
}

enum PSTraceDimension: String, Codable, CaseIterable, Sendable {
    case core
    case lifecycle
    case network
    case recovery
    case mediaSupply = "media_supply"
    case presentation
    case input
    case nativeVideo = "native_video"
    case frontend
    case engineLog = "engine_log"
}

enum PSTraceImportance: String, Codable, Comparable, Sendable {
    case essential
    case key
    case debug
    case raw

    private var rank: Int {
        switch self {
        case .essential: 0
        case .key: 1
        case .debug: 2
        case .raw: 3
        }
    }

    static func < (lhs: Self, rhs: Self) -> Bool {
        lhs.rank < rhs.rank
    }
}

enum PSTraceValue: Codable, Equatable, Sendable {
    case string(String)
    case integer(Int64)
    case double(Double)
    case bool(Bool)
    case array([PSTraceValue])
    case object([String: PSTraceValue])
    case null

    init(from decoder: any Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let value = try? container.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? container.decode(Int64.self) {
            self = .integer(value)
        } else if let value = try? container.decode(Double.self) {
            self = .double(value)
        } else if let value = try? container.decode(String.self) {
            self = .string(value)
        } else if let value = try? container.decode([PSTraceValue].self) {
            self = .array(value)
        } else {
            self = .object(try container.decode([String: PSTraceValue].self))
        }
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let value): try container.encode(value)
        case .integer(let value): try container.encode(value)
        case .double(let value): try container.encode(value)
        case .bool(let value): try container.encode(value)
        case .array(let value): try container.encode(value)
        case .object(let value): try container.encode(value)
        case .null: try container.encodeNil()
        }
    }
}

extension PSTraceValue: ExpressibleByStringLiteral {
    init(stringLiteral value: String) {
        self = .string(value)
    }
}

extension PSTraceValue: ExpressibleByIntegerLiteral {
    init(integerLiteral value: Int64) {
        self = .integer(value)
    }
}

extension PSTraceValue: ExpressibleByFloatLiteral {
    init(floatLiteral value: Double) {
        self = .double(value)
    }
}

extension PSTraceValue: ExpressibleByBooleanLiteral {
    init(booleanLiteral value: Bool) {
        self = .bool(value)
    }
}

struct PSTraceEnvelope: Codable, Equatable, Sendable {
    static let schemaVersion = 3

    let schemaVersion: Int
    let seq: UInt64
    let tsMs: UInt64
    let traceMode: String
    let traceProfile: String
    let dimension: String
    let importance: String
    let category: String
    let domain: String
    let event: String
    let sessionId: String?
    let payload: [String: PSTraceValue]
}

struct PSTraceDraft: Sendable {
    let category: PSTraceCategory
    let domain: String
    let event: String
    let payload: [String: PSTraceValue]
    let dimension: PSTraceDimension
    let importance: PSTraceImportance
    let operationID: String?
    var attemptID: String? {
        guard case .string(let id) = payload["attemptId"], UUID(uuidString: id) != nil else { return nil }
        return id
    }
    var isStreamBoundary: Bool { ["streamRequested", "streamFailed", "streamEnded"].contains(event) }
    var isIssue: Bool {
        event.hasSuffix("Failed") || ["videoStalled", "streamInterrupted", "networkLost", "mediaStartupTimeout", "streamHealthDegraded"].contains(event)
    }
    // 在事件入口采样，写入队列等待只计入独立的诊断字段。
    let tsMs = UInt64(max(0, Date().timeIntervalSince1970 * 1_000))
    let monotonicMs = ProcessInfo.processInfo.systemUptime * 1_000
}

struct PSTraceRecord: Codable, Equatable, Identifiable, Sendable {
    let id: String
    let startedAt: Date
    var endedAt: Date?
    var isActive = false
    var operation: String? = nil
    var isStream = false
    var trimmedParts = 0
    var partialStart = false
}
