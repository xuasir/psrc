import Foundation
import OSLog

struct PSTraceStorageFailure: Error, LocalizedError, Sendable {
    let stage: String
    let code: Int
    var errorDescription: String? { "Trace 保存失败（\(stage)，错误 \(code)），请恢复存储后重新导出。" }
}

struct PSTraceWriterStatus: Sendable {
    let storageFailure: PSTraceStorageFailure?
    let storageFailures: Int
    let storageDroppedRows: Int
    let droppedRows: Int
    let pendingRows: Int
    let highWaterRows: Int
    let bufferedBytes: Int
}

final class PSTraceWriter: @unchecked Sendable {
    private struct DropCounters {
        var essential = 0
        var key = 0
        var debug = 0
        var raw = 0
        var count: Int { essential + key + debug + raw }
        mutating func increment(_ importance: PSTraceImportance) {
            switch importance {
            case .essential: essential += 1
            case .key: key += 1
            case .debug: debug += 1
            case .raw: raw += 1
            }
        }
    }

    private let rootDirectory: URL
    private let queue = PSTraceWorker()
    private let stateLock = NSLock()
    private let encoder: JSONEncoder
    private let logger: Logger
    private let launchSessionID: String
    private let budgetOverride: PSTraceBudget?

    private var storedProfile: PSTraceProfile
    private var effectiveProfileValue: PSTraceProfile
    private var pendingRows = 0
    private var highWaterRows = 0
    private var dropNoticeScheduled = false
    private var lastDropNoticeAtMs: Double = -.infinity
    private var totalDrops = DropCounters()
    private var sequence: UInt64 = 0
    private var fileID: UInt64 = 0
    private var fileHandle: FileHandle?
    private var activeFileURL: URL?
    private var bytesWritten: UInt64 = 0
    private var bufferedLines: [Data] = []
    private var bufferedBytes = 0
    private var storageFailure: PSTraceStorageFailure?
    private var storageFailures = 0
    private var storageDroppedRows = 0
    private var unreportedStorageDrops = 0
    private var durabilityUncertainRows = 0
    private var lastOpenAttemptAt: Double = -.infinity
    private var flushScheduled = false
    private var dropCounters = DropCounters()
    private var capture: PSTraceRecord?
    private var captureHandle: FileHandle?
    private var captureBytes: UInt64 = 0
    private var captureActive = false
    var isCapturing: Bool { stateLock.withLock { captureActive } }

    private let sessions: PSTraceSessions
    private var lastIssues: [String: Date] = [:]
    private var lightweight: Bool

    private var effectiveRecordingProfile: PSTraceProfile {
        stateLock.withLock {
            captureActive ? .dev : effectiveProfileValue
        }
    }

    init(
        rootDirectory: URL = PSTraceWriter.defaultRootDirectory(),
        profile: PSTraceProfile = PSTracePolicy.defaultProfile,
        launchSessionID: String = UUID().uuidString,
        budgetOverride: PSTraceBudget? = nil,
        lightweight: Bool = false
    ) {
        self.rootDirectory = rootDirectory
        storedProfile = profile
        effectiveProfileValue = profile
        self.launchSessionID = launchSessionID
        self.budgetOverride = budgetOverride
        self.lightweight = lightweight
        sessions = PSTraceSessions(root: rootDirectory.appendingPathComponent("sessions"))
        encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        logger = Logger(
            subsystem: Bundle.main.bundleIdentifier ?? "com.xuasir.psrcc.ios",
            category: "RuntimeTrace"
        )
        self.queue.async { [weak self] in
            self?.sessions.prune()
            self?.pruneCaptureRecords()
            PSTraceExport.removeStaleFiles()
            self?.openFile(reason: "initial")
        }
    }

    deinit {
        // 每个正在执行的任务持有 writer，最后一个引用释放时已取得资源的独占所有权。
        closeHandles()
    }

    private func closeHandles() {
        emitDropNotice(force: true)
        flushBuffer()
        try? fileHandle?.close()
        try? captureHandle?.close()
        sessions.flush()
    }

    var currentProfile: PSTraceProfile {
        stateLock.withLock { storedProfile }
    }

    var detailed: Bool { stateLock.withLock { captureActive || (effectiveProfileValue == .dev && !lightweight) } }

    func shouldRecordFrame(_ count: UInt64) -> Bool {
        stateLock.withLock {
            if captureActive { return true }
            let stride: UInt64 = lightweight ? 60 : (storedProfile == .dev ? 6 : 30)
            return storedProfile != .off && (count == 1 || count.isMultiple(of: stride))
        }
    }

    func status() async -> PSTraceWriterStatus {
        await withCheckedContinuation { continuation in
            queue.async {
                let pressure = self.stateLock.withLock { (self.pendingRows, self.highWaterRows, self.totalDrops.count) }
                continuation.resume(
                    returning: PSTraceWriterStatus(
                        storageFailure: self.storageFailure, storageFailures: self.storageFailures,
                        storageDroppedRows: self.storageDroppedRows, droppedRows: pressure.2, pendingRows: pressure.0,
                        highWaterRows: pressure.1, bufferedBytes: self.bufferedBytes))
            }
        }
    }

    func record(_ draft: PSTraceDraft) {
        let profile = stateLock.withLock { captureActive ? .dev : storedProfile }
        guard
            PSTracePolicy.shouldRecord(
                profile: profile,
                importance: draft.importance
            )
        else {
            if profile == .off, draft.isStreamBoundary {
                queue.async { [weak self] in self?.sessions.observeDisabledBoundary(draft) }
            }
            return
        }

        let shouldSample = stateLock.withLock { lightweight && !captureActive }
        if shouldSample && !PSTracePolicy.shouldRecordLightweight(draft) {
            return
        }

        var shouldDrop = false
        var scheduleNotice = false
        stateLock.lock()
        if pendingRows >= PSTracePolicy.pendingLimit(for: draft.importance) {
            shouldDrop = true
            dropCounters.increment(draft.importance)
            totalDrops.increment(draft.importance)
            let now = ProcessInfo.processInfo.systemUptime * 1_000
            if !dropNoticeScheduled,
                now - lastDropNoticeAtMs >= Double(PSTracePolicy.budgetNoticeIntervalMs)
            {
                dropNoticeScheduled = true
                scheduleNotice = true
            }
        } else {
            pendingRows += 1
            highWaterRows = max(highWaterRows, pendingRows)
        }
        stateLock.unlock()

        if shouldDrop {
            if scheduleNotice {
                queue.async { [weak self] in self?.emitDropNotice(force: false) }
            }
            return
        }

        queue.async { [weak self] in
            guard let self else { return }
            self.append(draft)
            self.stateLock.withLock {
                self.pendingRows = max(0, self.pendingRows - 1)
            }
        }
    }

    func setProfile(_ profile: PSTraceProfile) {
        guard stateLock.withLock({
            if storedProfile == profile { return false }
            storedProfile = profile
            return true
        }) else { return }
        queue.async { [weak self] in
            guard let self else { return }
            self.flushForBoundary()
            // 配置按IO队列顺序生效，已接收事件和尾部摘要先按原级别落盘。
            self.stateLock.withLock { self.effectiveProfileValue = profile }
            try? self.fileHandle?.close()
            self.fileHandle = nil
            self.activeFileURL = nil
            self.bytesWritten = 0
            self.openFile(reason: "traceConfigChanged", force: true)
        }
    }

    func flush() async {
        await withCheckedContinuation { continuation in
            queue.async { [weak self] in
                self?.flushForBoundary()
                continuation.resume()
            }
        }
    }

    func traceFiles() async -> [URL] {
        await withCheckedContinuation { continuation in
            queue.async { [weak self] in
                guard let self else {
                    continuation.resume(returning: [])
                    return
                }
                self.flushForBoundary()
                continuation.resume(returning: self.listTraceFiles())
            }
        }
    }

    func clearFiles() async {
        await withCheckedContinuation { continuation in
            queue.async { [weak self] in
                guard let self else {
                    continuation.resume()
                    return
                }
                self.flushForBoundary()
                self.finishCaptureInternal()
                self.sessions.clear()
                self.lastIssues.removeAll()
                for record in self.captureRecords() {
                    try? FileManager.default.removeItem(at: self.captureURL(record))
                    try? FileManager.default.removeItem(at: self.captureMetadataURL(record))
                }
                try? self.fileHandle?.close()
                self.fileHandle = nil
                self.activeFileURL = nil
                for url in self.listTraceFiles() {
                    try? FileManager.default.removeItem(at: url)
                }
                self.bytesWritten = 0
                self.openFile(reason: "filesCleared", force: true)
                NotificationCenter.default.post(name: .psTraceHistoryChanged, object: nil)
                continuation.resume()
            }
        }
    }

    func export(_ selection: PSTraceExportSelection) async throws -> URL {
        try await withCheckedThrowingContinuation { continuation in
            queue.async {
                do {
                    self.flushForBoundary()
                    let files: [URL]
                    var metadata: PSTraceRecord?
                    switch selection {
                    case .all, .current:
                        if let failure = self.storageFailure { throw failure }
                        let available = self.listTraceFiles()
                        files = selection == .all ? available : Array(available.suffix(1))
                    case .latestStream:
                        let latest = try self.sessions.record()
                        metadata = latest
                        files = try self.sessions.files(for: latest.id)
                    case .record(let id):
                        if let record = self.captureRecords().first(where: { $0.id == id }) {
                            metadata = record
                            try self.captureHandle?.synchronize()
                            files = [self.captureURL(record)]
                        } else {
                            let record = try self.sessions.record(id)
                            metadata = record
                            files = try self.sessions.files(for: id)
                        }
                    }
                    continuation.resume(returning: try PSTraceExport.copy(files, record: metadata))
                } catch { continuation.resume(throwing: error) }
            }
        }
    }

    func setLightweight(_ enabled: Bool) {
        stateLock.withLock { lightweight = enabled }
    }

    func startCapture() async throws {
        try await withCheckedThrowingContinuation {
            (continuation: CheckedContinuation<Void, any Error>) in
            queue.async { [weak self] in
                guard let self else {
                    continuation.resume(throwing: CocoaError(.fileNoSuchFile))
                    return
                }
                guard self.capture == nil else {
                    continuation.resume(throwing: CocoaError(.fileWriteFileExists))
                    return
                }
                do {
                    try FileManager.default.createDirectory(
                        at: self.captureDirectory, withIntermediateDirectories: true)
                    self.flushForBoundary()
                    let record = PSTraceRecord(
                        id: UUID().uuidString, startedAt: Date(), endedAt: nil)
                    let url = self.captureURL(record)
                    guard FileManager.default.createFile(atPath: url.path, contents: nil) else {
                        throw CocoaError(.fileWriteUnknown)
                    }
                    self.captureHandle = try FileHandle(forWritingTo: url)
                    self.capture = record
                    self.captureBytes = 0
                    self.stateLock.withLock { self.captureActive = true }
                    try self.encoder.encode(record).write(
                        to: self.captureMetadataURL(record), options: .atomic)
                    self.rotateFile(
                        profile: self.effectiveRecordingProfile, reason: "diagnosticCaptureStarted")
                    guard self.fileHandle != nil else { throw self.storageFailure ?? PSTraceStorageFailure(stage: "open", code: 0) }
                    self.append(PSTraceDraft(category: .state, domain: "trace", event: "captureStarted", payload: [:],
                                             dimension: .core, importance: .essential, operationID: record.id))
                    self.pruneCaptureRecords()
                    NotificationCenter.default.post(name: .psTraceHistoryChanged, object: nil)
                    self.queue.asyncAfter(deadline: .now() + 300) { [weak self] in
                        guard self?.capture?.id == record.id else { return }
                        self?.finishCaptureInternal()
                    }
                    continuation.resume()
                } catch {
                    let failed = self.capture
                    self.finishCaptureInternal(failed: true)
                    if let failed {
                        try? FileManager.default.removeItem(at: self.captureURL(failed))
                        try? FileManager.default.removeItem(at: self.captureMetadataURL(failed))
                    }
                    continuation.resume(throwing: error)
                }
            }
        }
    }

    func stopCapture() async -> PSTraceRecord? {
        await withCheckedContinuation { continuation in
            queue.async { [weak self] in
                guard let self, let record = self.capture else {
                    continuation.resume(returning: nil)
                    return
                }
                self.finishCaptureInternal()
                continuation.resume(returning: record)
            }
        }
    }

    func diagnosticRecords() async -> [PSTraceRecord] {
        await withCheckedContinuation { continuation in
            queue.async { [weak self] in
                guard let self else {
                    continuation.resume(returning: [])
                    return
                }
                self.pruneCaptureRecords()
                self.sessions.prune()
                continuation.resume(returning: (self.captureRecords() + self.sessions.history()).sorted { $0.startedAt > $1.startedAt })
            }
        }
    }

    private var captureDirectory: URL {
        rootDirectory.appendingPathComponent("captures", isDirectory: true)
    }
    private func captureURL(_ record: PSTraceRecord) -> URL {
        captureDirectory.appendingPathComponent(record.id + ".jsonl")
    }
    private func captureMetadataURL(_ record: PSTraceRecord) -> URL {
        captureDirectory.appendingPathComponent(record.id + ".json")
    }

    private func saveIssueIfNeeded(_ draft: PSTraceDraft) {
        guard capture == nil, draft.importance <= .key, draft.isIssue else { return }
        let now = Date()
        lastIssues = lastIssues.filter { now.timeIntervalSince($0.value) < 60 }
        let key = (draft.attemptID ?? draft.domain) + "/" + draft.event
        guard lastIssues[key] == nil else { return }
        guard let source = activeFileURL else { return }
        do {
            flushBuffer()
            if let storageFailure { throw storageFailure }
            try FileManager.default.createDirectory(
                at: captureDirectory, withIntermediateDirectories: true)
            let record = PSTraceRecord(
                id: UUID().uuidString, startedAt: Date(), endedAt: Date(),
                operation: draft.event)
            try FileManager.default.copyItem(at: source, to: captureURL(record))
            lastIssues[key] = now
            try encoder.encode(record).write(to: captureMetadataURL(record), options: .atomic)
            pruneCaptureRecords()
            NotificationCenter.default.post(name: .psTraceHistoryChanged, object: nil)
        } catch { logger.error("Diagnostic snapshot could not be saved") }
    }

    private func appendCapture(_ data: Data) {
        guard let capture, let captureHandle else { return }
        guard captureBytes + UInt64(data.count) <= 32 * 1_024 * 1_024,
            Date().timeIntervalSince(capture.startedAt) < 300
        else {
            finishCaptureInternal()
            return
        }
        do {
            try captureHandle.write(contentsOf: data)
            captureBytes += UInt64(data.count)
        } catch { finishCaptureInternal(failed: true) }
    }

    private func finishCaptureInternal(failed: Bool = false) {
        guard var record = capture else { return }
        var complete = !failed
        do { try captureHandle?.synchronize() } catch { complete = false }
        try? captureHandle?.close()
        captureHandle = nil
        record.endedAt = complete ? Date() : nil
        try? encoder.encode(record).write(to: captureMetadataURL(record), options: .atomic)
        capture = nil
        stateLock.withLock { captureActive = false }
        if currentProfile != .dev, fileHandle != nil {
            rotateFile(profile: currentProfile, reason: "diagnosticCaptureEnded")
        }
        NotificationCenter.default.post(name: .psTraceHistoryChanged, object: nil)
    }

    private func captureRecords() -> [PSTraceRecord] {
        let files =
            (try? FileManager.default.contentsOfDirectory(
                at: captureDirectory, includingPropertiesForKeys: nil)) ?? []
        return files.filter { $0.pathExtension == "json" }.compactMap {
            guard let data = try? Data(contentsOf: $0),
                var record = try? JSONDecoder().decode(PSTraceRecord.self, from: data),
                UUID(uuidString: record.id) != nil,
                FileManager.default.fileExists(atPath: captureURL(record).path)
            else { return nil }
            record.isActive = record.id == capture?.id
            return record
        }.sorted { $0.startedAt > $1.startedAt }
    }

    private func pruneCaptureRecords() {
        for (index, record) in captureRecords().enumerated() where !record.isActive {
            if index >= 3 || Date().timeIntervalSince(record.startedAt) > 7 * 86_400 {
                try? FileManager.default.removeItem(at: captureURL(record))
                try? FileManager.default.removeItem(at: captureMetadataURL(record))
            }
        }
    }

    @discardableResult
    private func append(_ draft: PSTraceDraft) -> Bool {
        let profile = effectiveRecordingProfile
        guard PSTracePolicy.shouldRecord(profile: profile, importance: draft.importance)
        else { return false }
        if fileHandle == nil { openFile(reason: "writerRecovered") }
        var payload = PSTraceRedactor.redact(draft.payload)
        payload["platform"] = .string("ios")
        payload["lightweight"] = .bool(stateLock.withLock { lightweight && !captureActive })
        payload["sourceMonotonicMs"] = .double(draft.monotonicMs)
        payload["writerQueueDelayMs"] = .double(
            max(0, ProcessInfo.processInfo.systemUptime * 1_000 - draft.monotonicMs))
        if let operationID = draft.operationID {
            payload["operationId"] = .string(
                UUID(uuidString: operationID)?.uuidString ?? "unscoped")
        }
        if draft.isStreamBoundary {
            payload["launchQueueDropped"] = .count(stateLock.withLock { totalDrops.count })
            payload["launchStorageDropped"] = .count(storageDroppedRows)
            payload["launchStorageFailures"] = .count(storageFailures)
        }
        let nextSequence = sequence + 1
        guard
            var data = encode(
                draft: draft, payload: payload, profile: profile,
                sequence: nextSequence)
        else {
            countStorageDrops(1)
            return false
        }
        let budget = budget(for: profile)
        // 单行与编码缓冲都有独立上限；存储故障按丢失计数收口。
        guard data.count <= PSTracePolicy.maxRowBytes,
            UInt64(data.count) < budget.maxFileBytes
        else {
            countStorageDrops(1)
            return false
        }
        if fileHandle != nil, bytesWritten + UInt64(data.count) > budget.maxFileBytes {
            rotateFile(profile: profile, reason: "budgetRotate")
            guard
                let rotated = encode(
                    draft: draft, payload: payload, profile: profile,
                    sequence: sequence + 1)
            else {
                countStorageDrops(1)
                return false
            }
            data = rotated
        }
        sequence += 1
        appendCapture(data)
        do { try sessions.append(data, draft: draft) }
        catch { sessions.noteFailure(error) }
        guard fileHandle != nil,
            bytesWritten + UInt64(data.count) <= budget.maxFileBytes
        else {
            countStorageDrops(1)
            return false
        }
        if bufferedBytes + data.count > PSTracePolicy.maxBufferedBytes { flushBuffer() }
        guard fileHandle != nil else {
            countStorageDrops(1)
            return false
        }
        bufferedLines.append(data)
        bufferedBytes += data.count
        bytesWritten += UInt64(data.count)
        if draft.importance <= .key {
            logger.info("\(draft.domain, privacy: .public)/\(draft.event, privacy: .public)")
        }
        saveIssueIfNeeded(draft)
        if bufferedLines.count >= PSTracePolicy.batchRowLimit {
            flushBuffer()
        } else {
            scheduleFlushIfNeeded()
        }
        return fileHandle != nil
    }

    private func appendFileOpened(reason: String) {
        let profile = effectiveRecordingProfile
        guard profile != .off else { return }
        sequence += 1
        let budget = budget(for: profile)
        let envelope = PSTraceEnvelope(
            schemaVersion: PSTraceEnvelope.schemaVersion,
            seq: sequence,
            tsMs: Self.nowMs(),
            traceMode: profile.rawValue,
            traceProfile: profile.rawValue,
            dimension: PSTraceDimension.core.rawValue,
            importance: PSTraceImportance.essential.rawValue,
            category: PSTraceCategory.state.rawValue,
            domain: "trace",
            event: "fileOpened",
            sessionId: launchSessionID,
            payload: [
                "platform": .string("ios"),
                "reason": .string(reason),
                "lightweight": .bool(stateLock.withLock { lightweight && !captureActive }),
                "maxFileBytes": .integer(Int64(budget.maxFileBytes)),
                "maxFiles": .integer(Int64(budget.maxFiles)),
                "sourceMonotonicMs": .double(ProcessInfo.processInfo.systemUptime * 1_000),
                "pendingRowLimit": .integer(Int64(PSTracePolicy.pendingRowLimit)),
                "maxRowBytes": .integer(Int64(PSTracePolicy.maxRowBytes)),
                "storageFailures": .integer(Int64(storageFailures)),
                "storageDroppedRows": .integer(Int64(storageDroppedRows)),
                "durabilityUncertainRows": .integer(Int64(durabilityUncertainRows)),
                "queueDroppedRowsTotal": .integer(Int64(stateLock.withLock { totalDrops.count })),
                "essentialDroppedTotal": .integer(
                    Int64(stateLock.withLock { totalDrops.essential })),
                "keyDroppedTotal": .integer(Int64(stateLock.withLock { totalDrops.key })),
                "debugDroppedTotal": .integer(Int64(stateLock.withLock { totalDrops.debug })),
                "rawDroppedTotal": .integer(Int64(stateLock.withLock { totalDrops.raw })),
            ]
        )
        guard var data = try? encoder.encode(envelope) else { return }
        data.append(0x0A)
        bufferedLines.append(data)
        bufferedBytes += data.count
        bytesWritten += UInt64(data.count)
        flushBuffer()
    }

    private func encode(
        draft: PSTraceDraft,
        payload: [String: PSTraceValue],
        profile: PSTraceProfile,
        sequence: UInt64
    ) -> Data? {
        let envelope = PSTraceEnvelope(
            schemaVersion: PSTraceEnvelope.schemaVersion,
            seq: sequence,
            tsMs: draft.tsMs,
            traceMode: profile.rawValue,
            traceProfile: profile.rawValue,
            dimension: draft.dimension.rawValue,
            importance: draft.importance.rawValue,
            category: draft.category.rawValue,
            domain: draft.domain,
            event: draft.event,
            sessionId: launchSessionID,
            payload: payload
        )
        guard var data = try? encoder.encode(envelope) else { return nil }
        data.append(0x0A)
        return data
    }

    private func openFile(reason: String, force: Bool = false) {
        let profile = effectiveRecordingProfile
        guard profile != .off else { return }
        let now = ProcessInfo.processInfo.systemUptime
        guard force || now - lastOpenAttemptAt >= PSTracePolicy.storageRetryInterval else {
            return
        }
        lastOpenAttemptAt = now
        let previousFailure = storageFailure
        do {
            try FileManager.default.createDirectory(at: rootDirectory, withIntermediateDirectories: true)
            var directory = rootDirectory
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try directory.setResourceValues(values)
            var url: URL
            repeat {
                url = rootDirectory.appendingPathComponent("runtime-trace-ios-\(Self.nowMs())-\(fileID).jsonl")
                fileID += 1
            } while FileManager.default.fileExists(atPath: url.path)
            guard FileManager.default.createFile(atPath: url.path, contents: nil) else {
                throw CocoaError(.fileWriteUnknown)
            }
            fileHandle = try FileHandle(forWritingTo: url)
            activeFileURL = url
            bytesWritten = 0
            storageFailure = nil
            pruneFiles(maxFiles: budget(for: profile).maxFiles)
            appendFileOpened(reason: reason)
            if previousFailure != nil, fileHandle != nil {
                append(
                    PSTraceDraft(
                        category: .state, domain: "trace",
                        event: "traceStorageRecovered",
                        payload: [
                            "failedStage": .string(previousFailure!.stage),
                            "errorCode": .integer(Int64(previousFailure!.code)),
                            "storageFailures": .integer(Int64(storageFailures)),
                            "storageDroppedRows": .integer(Int64(storageDroppedRows)),
                        ], dimension: .core, importance: .essential, operationID: nil))
            }
        } catch { failStorage(stage: "open", error: error, droppedRows: 0) }
    }

    private func rotateFile(profile: PSTraceProfile, reason: String) {
        flushBuffer()
        try? fileHandle?.close()
        fileHandle = nil
        activeFileURL = nil
        bytesWritten = 0
        openFile(reason: reason, force: true)
    }

    private func scheduleFlushIfNeeded() {
        guard !flushScheduled else { return }
        flushScheduled = true
        queue.asyncAfter(deadline: .now() + PSTracePolicy.flushInterval) { [weak self] in
            self?.flushBuffer()
        }
    }

    private func flushForBoundary() {
        sessions.flush()
        if fileHandle == nil, storageFailure != nil {
            openFile(reason: "boundaryRetry", force: true)
        }
        emitDropNotice(force: true)
        flushBuffer()
    }

    private func flushBuffer() {
        flushScheduled = false
        guard let handle = fileHandle, !bufferedLines.isEmpty else { return }
        for (index, data) in bufferedLines.enumerated() {
            var startOffset: UInt64?
            do {
                startOffset = try handle.offset()
                try handle.write(contentsOf: data)
            } catch {
                // 回退可能的半行，保留完整JSONL前缀；未写尾部进入明确丢失计数。
                if let startOffset { try? handle.truncate(atOffset: startOffset) }
                failStorage(
                    stage: "write", error: error,
                    droppedRows: bufferedLines.count - index)
                return
            }
        }
        let synchronizedRows = bufferedLines.count
        bufferedLines.removeAll(keepingCapacity: true)
        bufferedBytes = 0
        do { try handle.synchronize() } catch {
            durabilityUncertainRows += synchronizedRows
            failStorage(stage: "synchronize", error: error, droppedRows: 0)
        }
    }

    private func countStorageDrops(_ count: Int) {
        storageDroppedRows += count
        unreportedStorageDrops += count
    }

    private func failStorage(stage: String, error: any Error, droppedRows: Int) {
        storageFailures += 1
        countStorageDrops(droppedRows)
        storageFailure = PSTraceStorageFailure(stage: stage, code: (error as NSError).code)
        logger.error(
            "Trace storage failed: \(stage, privacy: .public), code \((error as NSError).code)")
        try? fileHandle?.close()
        fileHandle = nil
        activeFileURL = nil
        bufferedLines.removeAll(keepingCapacity: false)
        bufferedBytes = 0
        bytesWritten = 0
    }

    private func emitDropNotice(force: Bool) {
        guard fileHandle != nil else {
            stateLock.withLock { dropNoticeScheduled = false }
            return
        }
        let now = ProcessInfo.processInfo.systemUptime * 1_000
        let counters = stateLock.withLock { () -> (DropCounters, DropCounters, Int)? in
            dropNoticeScheduled = false
            guard dropCounters.count > 0 || unreportedStorageDrops > 0 else { return nil }
            guard
                force
                    || now - lastDropNoticeAtMs
                        >= Double(PSTracePolicy.budgetNoticeIntervalMs)
            else { return nil }
            lastDropNoticeAtMs = now
            return (dropCounters, totalDrops, highWaterRows)
        }
        guard let (delta, totals, highWater) = counters else { return }
        let storageDelta = unreportedStorageDrops
        let recorded = append(
            PSTraceDraft(
                category: .state, domain: "trace",
                event: "traceBudgetNotice",
                payload: [
                    "reason": .string("writerPressureOrStorageLoss"), "finalSummary": .bool(force),
                    "essentialDropped": .integer(Int64(delta.essential)),
                    "keyDropped": .integer(Int64(delta.key)),
                    "debugDropped": .integer(Int64(delta.debug)),
                    "rawDropped": .integer(Int64(delta.raw)),
                    "essentialDroppedTotal": .integer(Int64(totals.essential)),
                    "keyDroppedTotal": .integer(Int64(totals.key)),
                    "debugDroppedTotal": .integer(Int64(totals.debug)),
                    "rawDroppedTotal": .integer(Int64(totals.raw)),
                    "storageDropped": .integer(Int64(storageDelta)),
                    "storageDroppedRows": .integer(Int64(storageDroppedRows)),
                    "pendingRows": .integer(Int64(stateLock.withLock { pendingRows })),
                    "highWaterRows": .integer(Int64(highWater)),
                    "pendingRowLimit": .integer(Int64(PSTracePolicy.pendingRowLimit)),
                ], dimension: .core, importance: .essential, operationID: nil))
        if recorded {
            stateLock.withLock {
                dropCounters.essential -= delta.essential
                dropCounters.key -= delta.key
                dropCounters.debug -= delta.debug
                dropCounters.raw -= delta.raw
            }
            unreportedStorageDrops = max(0, unreportedStorageDrops - storageDelta)
        }
    }

    private func listTraceFiles() -> [URL] {
        let urls =
            (try? FileManager.default.contentsOfDirectory(
                at: rootDirectory,
                includingPropertiesForKeys: [.contentModificationDateKey],
                options: [.skipsHiddenFiles]
            )) ?? []
        return
            urls
            .filter {
                $0.lastPathComponent.hasPrefix("runtime-trace-ios-")
                    && $0.pathExtension == "jsonl"
            }
            .sorted { lhs, rhs in
                let left = Self.traceFileOrder(lhs)
                let right = Self.traceFileOrder(rhs)
                if left.timestamp != right.timestamp {
                    return left.timestamp < right.timestamp
                }
                if left.fileID != right.fileID {
                    return left.fileID < right.fileID
                }
                return lhs.lastPathComponent < rhs.lastPathComponent
            }
    }

    private func pruneFiles(maxFiles: Int) {
        guard maxFiles > 0 else { return }
        let files = listTraceFiles()
        guard files.count > maxFiles else { return }
        for url in files.prefix(files.count - maxFiles) where url != activeFileURL {
            try? FileManager.default.removeItem(at: url)
        }
    }

    private func budget(for profile: PSTraceProfile) -> PSTraceBudget {
        budgetOverride ?? PSTracePolicy.budget(for: profile)
    }

    static func defaultRootDirectory() -> URL {
        let applicationSupport =
            FileManager.default.urls(
                for: .applicationSupportDirectory,
                in: .userDomainMask
            ).first ?? FileManager.default.temporaryDirectory
        return
            applicationSupport
            .appendingPathComponent("PSRC", isDirectory: true)
            .appendingPathComponent("RuntimeTrace", isDirectory: true)
    }

    private static func nowMs() -> UInt64 {
        UInt64(max(0, Date().timeIntervalSince1970 * 1_000))
    }

    private static func traceFileOrder(_ url: URL) -> (timestamp: UInt64, fileID: UInt64) {
        let components = url.deletingPathExtension().lastPathComponent.split(separator: "-")
        guard components.count >= 2 else { return (0, 0) }
        return (
            UInt64(components[components.count - 2]) ?? 0,
            UInt64(components[components.count - 1]) ?? 0
        )
    }
}

extension NSLock {
    fileprivate func withLock<Value>(_ operation: () throws -> Value) rethrows -> Value {
        lock()
        defer { unlock() }
        return try operation()
    }
}
