import Foundation

/// 媒体恢复只接受本次恢复请求之后的代次，命令返回与媒体到达顺序均可成立。
final class PSMediaGate: @unchecked Sendable {
    private let lock = NSLock()
    private var enabled = true
    private var generation: UInt64
    private var resumeAfter: UInt64?

    init(generation: UInt64) { self.generation = generation }
    func pause() { lock.withLock { enabled = false } }
    func prepareResume() { lock.withLock { enabled = false; resumeAfter = generation } }
    func resume() { lock.withLock { enabled = true } }
    func beginGeneration(_ value: UInt64) { lock.withLock { generation = max(generation, value) } }
    var canConsume: Bool { lock.withLock { enabled && (resumeAfter.map { generation > $0 } ?? true) } }
}

/// 只串行化宿主命令；协议状态仍由 Rust 会话推进。
@MainActor
final class PSStreamTransitionQueue {
    private var tail: Task<Void, Error>?
    private var revision: UInt64 = 0
    private var closed = false

    func submit(_ operation: @escaping @MainActor @Sendable () async throws -> Void) async throws {
        guard !closed else { throw CancellationError() }
        revision &+= 1
        let current = revision, previous = tail
        let task = Task { [weak self] in
            _ = try? await previous?.value
            try Task.checkCancellation()
            guard let self, !self.closed else { throw CancellationError() }
            try await operation()
        }
        tail = task
        defer { if current == revision { tail = nil } }
        try await task.value
    }

    func close() async {
        closed = true; revision &+= 1
        let task = tail
        task?.cancel()
        _ = try? await task?.value
        tail = nil
    }
}
