import Foundation

/// 使用生产 Foundation 组件验证异步交错；无需模拟器或原生媒体替身。
@main
struct PSStreamLifecycleTests {
    enum Failure: Error { case check(String), command }
    @MainActor
    private final class Signal {
        private var fired = false
        private var waiter: CheckedContinuation<Void, Never>?
        func fire() { fired = true; waiter?.resume(); waiter = nil }
        func wait() async { if !fired { await withCheckedContinuation { waiter = $0 } } }
    }
    @MainActor
    private final class Barrier {
        let entered = Signal()
        private var waiter: CheckedContinuation<Void, Never>?
        func hold() async {
            await withCheckedContinuation { waiter = $0; entered.fire() }
        }
        func release() { waiter?.resume(); waiter = nil }
    }
    private static func check(_ condition: Bool, _ message: String) throws {
        if !condition { throw Failure.check(message) }
    }

    static func generations() throws {
        let gate = PSMediaGate(generation: 1)
        try check(gate.canConsume, "首代媒体开放")
        gate.pause(); gate.beginGeneration(2)
        try check(!gate.canConsume, "暂停期间新代次保持关闭")
        gate.prepareResume(); gate.resume()
        try check(!gate.canConsume, "恢复前收到的代次继续等待")
        gate.beginGeneration(1)
        try check(!gate.canConsume, "迟到代次维持门控")
        gate.beginGeneration(3)
        try check(gate.canConsume, "恢复命令先返回时，新代次开放媒体")
        gate.pause(); gate.prepareResume(); gate.beginGeneration(4)
        try check(!gate.canConsume, "新代次先到达时等待恢复命令")
        gate.resume()
        try check(gate.canConsume, "恢复命令返回后开放已到达的新代次")
        gate.pause(); gate.beginGeneration(5); gate.prepareResume(); gate.resume()
        try check(!gate.canConsume, "第二次恢复等待自己的新代次")
        gate.beginGeneration(6)
        try check(gate.canConsume, "第二次恢复开放新代次")
    }

    @MainActor
    static func serialCommands() async throws {
        let queue = PSStreamTransitionQueue(), barrier = Barrier(), submitted = Signal()
        var events: [String] = []
        let first = Task {
            try await queue.submit { events.append("pause"); await barrier.hold(); events.append("pauseDone") }
        }
        await barrier.entered.wait()
        let second = Task {
            submitted.fire()
            try await queue.submit { events.append("resume") }
        }
        await submitted.wait()
        try check(events == ["pause"], "恢复命令等待暂停命令返回")
        barrier.release()
        try await first.value; try await second.value
        try check(events == ["pause", "pauseDone", "resume"], "命令保持提交顺序")
        await queue.close()
    }

    @MainActor
    static func failedCommand() async throws {
        let queue = PSStreamTransitionQueue(), barrier = Barrier(), submitted = Signal()
        var recovered = false
        let first = Task { try await queue.submit { await barrier.hold(); throw Failure.command } }
        await barrier.entered.wait()
        let next = Task {
            submitted.fire()
            try await queue.submit { recovered = true }
        }
        await submitted.wait(); barrier.release()
        do { try await first.value; throw Failure.check("失败命令需返回错误") }
        catch Failure.command {}
        try await next.value
        try check(recovered, "失败命令之后允许明确恢复操作")
        await queue.close()
    }

    @MainActor
    static func closedQueue() async throws {
        let queue = PSStreamTransitionQueue(), barrier = Barrier(), submitted = Signal(), closing = Signal()
        var lateCommands = 0
        let first = Task { try await queue.submit { await barrier.hold() } }
        await barrier.entered.wait()
        let pending = Task {
            submitted.fire()
            try await queue.submit { lateCommands += 1 }
        }
        await submitted.wait()
        let stopped = Task { closing.fire(); await queue.close() }
        await closing.wait(); barrier.release()
        try await first.value; await stopped.value
        do { try await pending.value; throw Failure.check("退出需取消等待中的命令") }
        catch is CancellationError {}
        do { try await queue.submit { lateCommands += 1 }; throw Failure.check("关闭后需拒绝迟到命令") }
        catch is CancellationError {}
        try check(lateCommands == 0, "退出之后保持零额外命令")
    }

    @MainActor
    static func main() async throws {
        try generations()
        try await serialCommands()
        try await failedCommand()
        try await closedQueue()
        print("PSStreamLifecycle: 4 项定向测试通过")
    }
}
