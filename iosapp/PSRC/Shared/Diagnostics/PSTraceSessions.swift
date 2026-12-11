import Foundation

enum PSTraceExportSelection: Equatable, Sendable { case latestStream, current, all, record(String) }

enum PSTraceExport {
    static var directory: URL { FileManager.default.temporaryDirectory.appendingPathComponent("PSRC-TraceExports") }

    static func copy(_ files: [URL], record: PSTraceRecord? = nil) throws -> URL {
        guard !files.isEmpty else { throw CocoaError(.fileNoSuchFile) }
        let fm = FileManager.default
        try fm.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent("PSRC-iOS-Trace-\(UUID().uuidString).jsonl")
        try Data().write(to: url, options: .withoutOverwriting)
        do {
            let output = try FileHandle(forWritingTo: url)
            defer { try? output.close() }
            for (index, file) in files.enumerated() {
                let input = try FileHandle(forReadingFrom: file)
                defer { try? input.close() }
                if index == 0, let record {
                    // 给首条现有事件添加归档范围，保留原始 seq、时间戳和其余行。
                    guard let chunk = try input.read(upToCount: PSTracePolicy.maxRowBytes + 1),
                          let newline = chunk.firstIndex(of: 0x0A),
                          var row = try JSONSerialization.jsonObject(with: chunk[..<newline]) as? [String: Any],
                          var payload = row["payload"] as? [String: Any] else { throw CocoaError(.fileReadCorruptFile) }
                    payload["archive"] = ["kind": record.isStream ? "stream" : record.operation == nil ? "manual" : "issue",
                                          "active": record.isActive, "ended": record.endedAt != nil,
                                          "partialStart": record.partialStart, "trimmedParts": record.trimmedParts] as [String: Any]
                    row["payload"] = payload
                    try output.write(contentsOf: JSONSerialization.data(withJSONObject: row, options: [.sortedKeys, .withoutEscapingSlashes]))
                    try output.write(contentsOf: chunk[newline...])
                }
                while let data = try input.read(upToCount: 256 * 1024), !data.isEmpty {
                    try output.write(contentsOf: data)
                }
            }
            try output.synchronize()
            return url
        } catch {
            try? fm.removeItem(at: url)
            throw error
        }
    }

    static func removeStaleFiles() {
        let fm = FileManager.default
        for file in (try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [] {
            if let date = try? file.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate,
               Date().timeIntervalSince(date) > 86_400 { try? fm.removeItem(at: file) }
        }
    }
}

/// 串流归档与全应用文件共享已经脱敏、编码并编号的行。只在日志线程访问。
final class PSTraceSessions {
    private let root: URL
    private let segmentBytes: Int
    private let fm = FileManager.default
    private var pendingAttempt: String?
    private var active: PSTraceRecord?
    private var handle: FileHandle?
    private var part = 0
    private var bytes = 0
    private var failure: (id: String, error: Error)?

    init(root: URL, segmentBytes: Int = 8 * 1024 * 1024) {
        self.root = root
        self.segmentBytes = segmentBytes
    }

    private func directory(_ id: String) -> URL { root.appendingPathComponent(id, isDirectory: true) }
    private func metadata(_ id: String) -> URL { directory(id).appendingPathComponent("record.json") }
    private func save(_ record: PSTraceRecord) throws {
        try JSONEncoder().encode(record).write(to: metadata(record.id), options: .atomic)
    }

    func history() -> [PSTraceRecord] {
        let directories = (try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? []
        return directories.compactMap { folder -> PSTraceRecord? in
            let id = folder.lastPathComponent
            guard UUID(uuidString: id) != nil,
                  let data = try? Data(contentsOf: metadata(id)),
                  var record = try? JSONDecoder().decode(PSTraceRecord.self, from: data),
                  record.id == id else { return nil }
            record.isActive = active?.id == id
            return record
        }.sorted { $0.startedAt > $1.startedAt }
    }

    private func parts(_ id: String) throws -> [URL] {
        try fm.contentsOfDirectory(at: directory(id), includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "jsonl" }.sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    func record(_ id: String? = nil) throws -> PSTraceRecord {
        if let failure, id == nil || id == failure.id { throw failure.error }
        guard let record = history().first(where: { id == nil || $0.id == id }) else { throw CocoaError(.fileNoSuchFile) }
        return record
    }

    func files(for id: String) throws -> [URL] {
        guard UUID(uuidString: id) != nil else { throw CocoaError(.fileNoSuchFile) }
        if let failure, failure.id == id { throw failure.error }
        return try parts(id)
    }

    func observeDisabledBoundary(_ draft: PSTraceDraft) {
        guard let id = draft.attemptID else { return }
        if draft.event == "streamRequested" { pendingAttempt = id }
        else {
            if active?.id == id { try? close(); active = nil }
            if pendingAttempt == id { pendingAttempt = nil }
        }
    }

    func append(_ data: Data, draft: PSTraceDraft) throws {
        guard let id = draft.attemptID else { return }
        if draft.event == "streamRequested" || pendingAttempt == id {
            pendingAttempt = nil
            try close()
            failure = nil
            let record = PSTraceRecord(id: id, startedAt: Date(timeIntervalSince1970: Double(draft.tsMs) / 1000), isStream: true, partialStart: draft.event != "streamRequested")
            active = record
            part = 0
            try fm.createDirectory(at: directory(id), withIntermediateDirectories: true)
            try save(record)
            prune()
            NotificationCenter.default.post(name: .psTraceHistoryChanged, object: nil)
        }
        guard var record = active, record.id == id else { return }
        if handle == nil || (bytes > 0 && bytes + data.count > segmentBytes) {
            try close()
            let url = directory(id).appendingPathComponent(String(format: "%08d.jsonl", part))
            try Data().write(to: url, options: .withoutOverwriting)
            handle = try FileHandle(forWritingTo: url)
            part += 1
            bytes = 0
            if part > 4 {
                // 保留首段及最近三段，历史页给出中间裁剪数。
                let expired = directory(id).appendingPathComponent(String(format: "%08d.jsonl", part - 4))
                try fm.removeItem(at: expired)
                record.trimmedParts += 1
                active = record
                try save(record)
            }
        }
        try handle?.write(contentsOf: data)
        bytes += data.count
        if draft.event == "streamEnded" || draft.event == "streamFailed" {
            try close()
            record.endedAt = Date()
            try save(record)
            active = nil
            NotificationCenter.default.post(name: .psTraceHistoryChanged, object: nil)
        }
    }

    private func close() throws {
        if let handle {
            defer { try? handle.close(); self.handle = nil }
            try handle.synchronize()
        }
    }

    func noteFailure(_ error: Error) {
        if let active { failure = (active.id, error) }
        try? handle?.close()
        handle = nil
        active = nil
    }

    func flush() {
        do { try handle?.synchronize() } catch { noteFailure(error) }
    }

    func prune() {
        for (index, record) in history().enumerated() where !record.isActive {
            if index >= 3 || Date().timeIntervalSince(record.startedAt) > 7 * 86_400 {
                try? fm.removeItem(at: directory(record.id))
            }
        }
    }

    func clear() {
        if let active { pendingAttempt = active.id }
        try? close()
        active = nil
        failure = nil
        try? fm.removeItem(at: root)
    }
}
