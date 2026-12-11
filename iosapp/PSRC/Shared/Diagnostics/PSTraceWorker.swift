import Foundation

/// 生产者只移交闭包。文件、历史索引和 JSON 编码都由同一个线程拥有。
final class PSTraceWorker: @unchecked Sendable {
    private final class Inbox: @unchecked Sendable {
        let condition = NSCondition()
        var work: [@Sendable () -> Void] = []
        var stopping = false

        func run() {
            while true {
                condition.lock()
                while work.isEmpty && !stopping { condition.wait() }
                let batch = work
                work.removeAll(keepingCapacity: false)
                let finished = stopping && batch.isEmpty
                condition.unlock()
                if finished { return }
                for job in batch { autoreleasepool(invoking: job) }
            }
        }
    }

    private let inbox: Inbox
    private let thread: Thread

    init() {
        let inbox = Inbox()
        self.inbox = inbox
        thread = Thread { inbox.run() }
        thread.name = "com.xuasir.psrcc.runtime-trace"
        thread.qualityOfService = .utility
        thread.start()
    }

    deinit {
        inbox.condition.lock()
        inbox.stopping = true
        inbox.condition.signal()
        inbox.condition.unlock()
    }

    func async(_ job: @escaping @Sendable () -> Void) {
        inbox.condition.lock()
        inbox.work.append(job)
        inbox.condition.signal()
        inbox.condition.unlock()
    }

    func asyncAfter(deadline: DispatchTime, execute job: @escaping @Sendable () -> Void) {
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: deadline) { [weak self] in self?.async(job) }
    }

}
