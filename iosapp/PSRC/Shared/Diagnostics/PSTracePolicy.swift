import Foundation

struct PSTraceBudget: Equatable, Sendable {
    let maxFileBytes: UInt64
    let maxFiles: Int
}

enum PSTracePolicy {
    static let pendingRowLimit = 4_096
    static let essentialReservedRows = 128
    static let detailPendingRowLimit = 2_048
    static let maxRowBytes = 64 * 1_024
    static let maxBufferedBytes = 1 * 1_024 * 1_024
    static let storageRetryInterval: TimeInterval = 1
    static let batchRowLimit = 128
    static let flushInterval: TimeInterval = 0.04
    static let budgetNoticeIntervalMs: UInt64 = 60_000

    static func pendingLimit(for importance: PSTraceImportance) -> Int {
        switch importance {
        case .essential: pendingRowLimit
        case .key: pendingRowLimit - essentialReservedRows
        case .debug, .raw: detailPendingRowLimit
        }
    }

    static func shouldRecordLightweight(_ draft: PSTraceDraft) -> Bool {
        guard draft.importance <= .key else { return false }
        if draft.payload["firstFrame"] == .bool(true) { return true }
        guard ["videoDecoded", "displaySubmit", "displayGPUCompleted", "displayPresent"].contains(draft.event),
              case .integer(let count) = draft.payload["count"] else { return true }
        return count == 1 || count.isMultiple(of: 60)
    }

    static var defaultProfile: PSTraceProfile {
        #if DEBUG
            .dev
        #else
            .production
        #endif
    }

    static func budget(for profile: PSTraceProfile) -> PSTraceBudget {
        switch profile {
        case .off:
            PSTraceBudget(maxFileBytes: 0, maxFiles: 0)
        case .production:
            PSTraceBudget(maxFileBytes: 8 * 1_024 * 1_024, maxFiles: 4)
        case .dev:
            PSTraceBudget(maxFileBytes: 32 * 1_024 * 1_024, maxFiles: 6)
        }
    }

    static func shouldRecord(
        profile: PSTraceProfile,
        importance: PSTraceImportance
    ) -> Bool {
        switch profile {
        case .off:
            false
        case .production:
            importance <= .key
        case .dev:
            true
        }
    }
}

