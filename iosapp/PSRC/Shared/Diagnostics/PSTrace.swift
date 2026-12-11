import Foundation

typealias PSTraceFields = [String: PSTraceValue]

extension PSTraceValue {
    static func count<T: BinaryInteger>(_ value: T) -> Self { .integer(Int64(clamping: value)) }
    static func measurement(_ value: Double?) -> Self {
        guard let value, value.isFinite else { return .null }
        return .double(value)
    }
}

enum PSTraceRedactor {
    private static let sensitive = ["token", "credential", "secret", "password", "authorization", "accountid", "accountname", "statevalue", "callback", "nickname", "address", "rpkey", "rpregistkey", "duid", "servermac", "keyboardtext", "loginpin", "pairingpin", "cookie", "hostname"]
    private static let secrets = try! NSRegularExpression(pattern: #"(?i)(?:https?://|\b[a-z][a-z0-9+.-]{0,31}://)[^\s,;]+|Bearer\s+[^\s,;]+|["']?(?:access[_-]?token|refresh[_-]?token|authorization|rpKey|rpRegistKey|loginPin|pairingPin8Digits|password|callback|cookie)["']?\s*[=:]\s*(?:"[^"]*"|'[^']*'|[^\s,;]+)"#)
    private static let addresses = try! NSRegularExpression(pattern: #"(?i)(?:\b(?:[0-9a-f]{2}:){5}[0-9a-f]{2}\b|(?<![\w:])(?:[0-9a-f]{0,4}:){2,7}[0-9a-f]{0,4}(?:%[\w.-]+)?(?![\w:])|\b(?:\d{1,3}\.){3}\d{1,3}\b|\b(?:address|hostname|duid|accountid|nickname|servermac)\s*[=:]\s*[^\s,;]+)"#)

    static func text(_ value: String, hideAddresses: Bool = true) -> String {
        var result = String(value.prefix(2048))
        // 枚举、普通错误码和 UUID 在绝大多数记录中占主导，直接跳过正则扫描。
        if result.utf8.allSatisfy({ byte in
            (65...90).contains(byte) || (97...122).contains(byte) || (48...57).contains(byte) || byte == 45 || byte == 95
        }) { return result }
        for pattern in hideAddresses ? [secrets, addresses] : [secrets] {
            result = pattern.stringByReplacingMatches(in: result, range: NSRange(result.startIndex..., in: result), withTemplate: "[redacted]")
        }
        return result
    }

    static func redact(_ fields: PSTraceFields) -> PSTraceFields {
        fields.reduce(into: [:]) { result, entry in
            let normalized = entry.key.lowercased().replacingOccurrences(of: "_", with: "")
            if case .bool = entry.value { result[entry.key] = entry.value }
            else if normalized == "pin" || sensitive.contains(where: normalized.contains) {
                result[entry.key] = "<redacted>"
            } else { result[entry.key] = clean(entry.value) }
        }
    }

    private static func clean(_ value: PSTraceValue) -> PSTraceValue {
        switch value {
        case .object(let fields): .object(redact(fields))
        case .array(let values): .array(values.map(clean))
        case .string(let string): .string(text(string))
        case .double(let number): .measurement(number)
        default: value
        }
    }
}

enum PSTrace {
    @TaskLocal static var attemptID: String?
    static let writer: PSTraceWriter = {
        // 在首个事件到达前恢复档位，包括关闭状态。
        struct Saved: Decodable { let general: PSGeneralSettings }
        let saved = UserDefaults.standard.data(forKey: PSRCSettingsStore.storageKey)
            .flatMap { try? JSONDecoder().decode(Saved.self, from: $0).general }
        return PSTraceWriter(profile: saved?.recordingProfile ?? PSTracePolicy.defaultProfile,
                             lightweight: saved?.traceLightweight ?? false)
    }()

    static func record(_ domain: String, _ event: String, _ dimension: PSTraceDimension,
                       _ fields: PSTraceFields = [:], category: PSTraceCategory = .event,
                       importance: PSTraceImportance = .key, operation: String? = nil, attempt: String? = nil) {
        var fields = fields
        if let id = attempt ?? attemptID { fields["attemptId"] = .string(id) }
        writer.record(.init(category: category, domain: domain, event: event, payload: fields,
                            dimension: dimension, importance: importance, operationID: operation))
    }

    static func install() {
        psrc_mobile_trace_set_sink({ level, target, line, stage, status, operation, attempt in
            guard let target, let stage else { return }
            let failed = level == 1 || status >= 400
            let fields: PSTraceFields = [
                "level": .count(level), "target": .string(String(cString: target)), "line": .count(line),
                "stage": .string(String(cString: stage)), "httpStatus": status > 0 ? .count(status) : .null
            ]
            PSTrace.record("rust", failed ? "nativeRequestFailed" : "nativeDiagnostic", .engineLog, fields, category: .log,
                   importance: level <= 3 ? .key : .debug,
                   operation: operation.map { String(cString: $0) }, attempt: attempt.map { String(cString: $0) })
        }, { level in
            let writer = PSTrace.writer
            return level <= 3 ? (writer.currentProfile != .off || writer.isCapturing) : writer.detailed
        })
        record("ios-app", "appLaunched", .lifecycle, [
            "version": .string(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""),
            "build": .string(Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? ""),
            "systemVersion": .string(ProcessInfo.processInfo.operatingSystemVersionString)
        ], importance: .essential)
    }

    static func domain(for action: String) -> String {
        switch action {
        case "authorizationURL", "exchange", "refresh", "identity": "ios-auth"
        case "scan", "devices", "probeReady", "wake": "ios-discovery"
        case "pair", "pairRemote", "validateAddress": "ios-pairing"
        default: "ios-streaming"
        }
    }
}

extension PSTrace {
    static func failureCode(_ error: Error) -> String {
        if error is CancellationError { return "cancelled" }
        switch error as? PSRCBridgeError {
        case .psnAuthenticationRequired: return "authorization"
        case .secureStorage: return "secureStorage"
        case .networkTimeout: return "timeout"
        case .capabilityUnavailable: return "capability"
        case .registrationRejected: return "registrationRejected"
        case .discoveryUnavailable: return "discoveryUnavailable"
        case .psnServiceRejected: return "serviceRejected"
        case .operationFailed(let code): return reason(code)
        case nil: return "operationFailed"
        }
    }

    /// 共享 Rust 在串流失败摘要中附带与这次 HTTP 响应配对的结构化字段。
    static func serviceFields(_ message: String) -> PSTraceFields {
        guard message.contains("interface=") else { return [:] }
        var fields: PSTraceFields = [:]
        for part in message.split(whereSeparator: { $0.isWhitespace || $0 == ";" }) {
            let pair = part.split(separator: "=", maxSplits: 1)
            guard pair.count == 2 else { continue }
            let value = pair[1]
            switch pair[0] {
            case "http":
                if let status = UInt16(value), (100...599).contains(status) { fields["httpStatus"] = .count(status) }
            case "interface", "service_code":
                if value != "unknown", value.utf8.count <= 64, value.utf8.allSatisfy({
                    (97...122).contains($0) || (65...90).contains($0) || (48...57).contains($0) || $0 == 95 || $0 == 45
                }) { fields[pair[0] == "interface" ? "operation" : "serviceCode"] = .string(String(value)) }
            case "response":
                if ["json", "html", "other"].contains(value) { fields["responseKind"] = .string(String(value)) }
            default: break
            }
        }
        return fields
    }

    /// 自由文本只映射为固定原因，避免把主机标识或服务端返回的内容写入文件。
    static func reason(_ message: String) -> String {
        if let field = message.split(whereSeparator: { $0 == ";" || $0.isWhitespace })
            .last(where: { $0.hasPrefix("psn_reason=") }) {
            let code = field.dropFirst("psn_reason=".count)
            switch code {
            case "create_session_timeout", "create_session_transport", "creation_evidence_pending",
                 "console_start_unconfirmed", "console_member_missing", "registration_data_missing",
                 "wait_offer_timeout", "wait_result_timeout", "wait_accept_timeout", "holepunch_timeout",
                 "creation_storage", "timeout", "service_rejected", "authorization", "psn_transport",
                 "signal_rejected", "protocol_invalid", "protocol_phase", "protocol_config",
                 "identity_mismatch", "backpressure", "receive_window", "rudp_exhausted", "socket_io":
                return String(code)
            default: break
            }
        }
        let lower = message.lowercased()
        for code in ["assembly", "gap", "bitstream", "reference", "decoder", "idr", "fec",
                     "microphone_permission", "microphone_route", "microphone", "timeout", "credential",
                     "remote_console_mismatch", "authorization", "connection refused", "cancelled", "display", "audio", "network"] {
            if lower.contains(code) { return code.replacingOccurrences(of: " ", with: "_") }
        }
        return message.isEmpty ? "none" : "other"
    }
}
