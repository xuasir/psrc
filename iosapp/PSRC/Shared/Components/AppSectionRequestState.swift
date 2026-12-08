import SwiftUI

// MARK: - 单一加载归属与分组错误恢复模型

struct SectionRequestFailure: Equatable, Sendable {
    let title: String
    let detail: String
    let isAuthenticationFailure: Bool

    init(title: String, detail: String, isAuthenticationFailure: Bool = false) {
        self.title = title
        self.detail = detail
        self.isAuthenticationFailure = isAuthenticationFailure
    }
}

enum SectionRequestStatus: Equatable, Sendable {
    case idle
    case loading(hasSnapshot: Bool)
    case loaded
    case failed(SectionRequestFailure, hasSnapshot: Bool)

    var isLoading: Bool {
        if case .loading = self { return true }
        return false
    }

    var hasSnapshot: Bool {
        switch self {
        case .idle: return false
        case .loading(let hasSnapshot): return hasSnapshot
        case .loaded: return true
        case .failed(_, let hasSnapshot): return hasSnapshot
        }
    }

    var failure: SectionRequestFailure? {
        if case .failed(let failure, _) = self { return failure }
        return nil
    }
}

struct AppRequestSourceItem: Identifiable, Sendable {
    let id: String
    let title: String
    let status: SectionRequestStatus
    let identifier: String
    let silentLoading: Bool
    let showsAuthenticationFailure: Bool
    let action: (@MainActor @Sendable () -> Void)?

    init(
        id: String,
        title: String,
        status: SectionRequestStatus,
        identifier: String = "",
        silentLoading: Bool = true,
        showsAuthenticationFailure: Bool = true,
        action: (@MainActor @Sendable () -> Void)? = nil
    ) {
        self.id = id
        self.title = title
        self.status = status
        self.identifier = identifier.isEmpty ? "request-source-\(id)" : identifier
        self.silentLoading = silentLoading
        self.showsAuthenticationFailure = showsAuthenticationFailure
        self.action = action
    }
}

// MARK: - 零 CLS 规划器（可独立单测）

struct AppGroupedRequestPlan: Equatable, Sendable {
    let showsColdInlineLoading: Bool
    let activeLoadingSourceIDs: [String]
    let failedSourceIDs: [String]

    var isHealthyEmpty: Bool {
        !showsColdInlineLoading && failedSourceIDs.isEmpty
    }
}

enum AppGroupedRequestPlanner: Sendable {
    /// 单一加载归属规则：
    /// 1. 已有快照的增量刷新（hasSnapshot == true）严禁向滚动流插入行内 loading，保证零 CLS；
    /// 2. 静默冷加载（silentLoading == true）由目标槽位的几何骨架屏负责，不叠加第二个 spinner；
    /// 3. 部分失败时逐源独立暴露恢复入口，不遮挡其他健康数据源内容。
    static func plan(for items: [AppRequestSourceItem]) -> AppGroupedRequestPlan {
        var coldLoadingIDs: [String] = []
        var failedIDs: [String] = []

        for item in items {
            switch item.status {
            case .loading(let hasSnapshot):
                if !hasSnapshot && !item.silentLoading {
                    coldLoadingIDs.append(item.id)
                }
            case .failed(let failure, _):
                if failure.isAuthenticationFailure && !item.showsAuthenticationFailure {
                    continue
                }
                failedIDs.append(item.id)
            case .idle, .loaded:
                break
            }
        }

        return AppGroupedRequestPlan(
            showsColdInlineLoading: !coldLoadingIDs.isEmpty,
            activeLoadingSourceIDs: coldLoadingIDs,
            failedSourceIDs: failedIDs
        )
    }
}

// MARK: - 分组与单源状态视图

struct AppGroupedRequestState: View {
    let items: [AppRequestSourceItem]
    var compact: Bool = false

    var body: some View {
        let plan = AppGroupedRequestPlanner.plan(for: items)
        if !plan.isHealthyEmpty {
            VStack(alignment: .leading, spacing: compact ? 6 : PSLayoutPolicy.itemSpacing) {
                if plan.showsColdInlineLoading {
                    HStack(spacing: 10) {
                        ProgressView()
                            .tint(PSThemePalette.brandAccent)
                        Text(psLocalizedString("request.loading_sources"))
                            .psFont(compact ? .caption : .subheadline, weight: .medium)
                            .foregroundStyle(PSThemePalette.textSecondary)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, compact ? 12 : 14)
                    .padding(.vertical, compact ? 8 : 12)
                    .frame(minHeight: PSControlMetrics.minimumHitTarget)
                    .psSurface(radius: compact ? PSLayoutPolicy.badgeRadius : PSLayoutPolicy.rowRadius)
                }

                ForEach(items.filter { plan.failedSourceIDs.contains($0.id) }) { item in
                    if let failure = item.status.failure {
                        if compact {
                            PSCompactRequestFailureRow(
                                sourceTitle: item.title,
                                failure: failure,
                                identifier: item.identifier,
                                action: item.action
                            )
                        } else {
                            PSRequestFailureRow(
                                sourceTitle: item.title,
                                failure: failure,
                                identifier: item.identifier,
                                action: item.action
                            )
                        }
                    }
                }
            }
        }
    }
}

struct AppSectionRequestState: View {
    let title: String
    let status: SectionRequestStatus
    var identifier: String = "section-request-state"
    var silentLoading: Bool = true
    var showsAuthenticationFailure: Bool = true
    var action: (@MainActor @Sendable () -> Void)? = nil

    var body: some View {
        AppGroupedRequestState(
            items: [
                AppRequestSourceItem(
                    id: identifier,
                    title: title,
                    status: status,
                    identifier: identifier,
                    silentLoading: silentLoading,
                    showsAuthenticationFailure: showsAuthenticationFailure,
                    action: action
                )
            ]
        )
    }
}

func mergedRequestFailureTitle(sourceTitle: String, failureTitle: String) -> String {
    if failureTitle.localizedCaseInsensitiveContains(sourceTitle) {
        return failureTitle
    }
    return "\(sourceTitle) · \(failureTitle)"
}

private struct PSRequestFailureRow: View {
    let sourceTitle: String
    let failure: SectionRequestFailure
    let identifier: String
    let action: (@MainActor @Sendable () -> Void)?

    var body: some View {
        Button {
            action?()
        } label: {
            HStack(alignment: .center, spacing: 12) {
                Image(systemName: failure.isAuthenticationFailure ? "person.crop.circle.badge.exclamationmark" : "exclamationmark.triangle.fill")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(PSThemePalette.danger)

                VStack(alignment: .leading, spacing: 2) {
                    Text(mergedRequestFailureTitle(sourceTitle: sourceTitle, failureTitle: failure.title))
                        .psFont(.subheadline, weight: .semibold)
                        .foregroundStyle(PSThemePalette.textPrimary)
                        .multilineTextAlignment(.leading)

                    Text(failure.detail)
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .multilineTextAlignment(.leading)
                }

                Spacer(minLength: 8)

                if action != nil {
                    Text(psLocalizedString("common.retry"))
                        .psFont(.caption, weight: .semibold)
                        .foregroundStyle(PSThemePalette.brandAccent)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .background {
                            RoundedRectangle(cornerRadius: PSLayoutPolicy.badgeRadius, style: .continuous)
                                .fill(PSThemePalette.brandAccent.opacity(0.14))
                        }
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
            .psSurface(radius: PSLayoutPolicy.rowRadius)
            .overlay {
                RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                    .strokeBorder(PSThemePalette.danger.opacity(0.35), lineWidth: 1)
            }
        }
        .buttonStyle(.plain)
        .disabled(action == nil)
        .accessibilityIdentifier(identifier)
    }
}

/// 二级紧凑故障提示条：无厚重卡片与红框，保留清晰排障文案与 44pt 整行可点重试热区。
private struct PSCompactRequestFailureRow: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let sourceTitle: String
    let failure: SectionRequestFailure
    let identifier: String
    let action: (@MainActor @Sendable () -> Void)?

    var body: some View {
        let resolvedTitle = mergedRequestFailureTitle(sourceTitle: sourceTitle, failureTitle: failure.title)
        Button {
            action?()
        } label: {
            Group {
                if dynamicTypeSize.isAccessibilitySize {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(alignment: .top, spacing: 8) {
                            failureIcon
                            compactMessage(title: resolvedTitle)
                                .psFont(.caption)
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        if action != nil {
                            retryLabel
                        }
                    }
                } else {
                    HStack(alignment: .center, spacing: 8) {
                        failureIcon

                        compactMessage(title: resolvedTitle)
                            .psFont(.caption)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)

                        Spacer(minLength: 6)

                        if action != nil {
                            retryLabel
                        }
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
            .background {
                RoundedRectangle(cornerRadius: PSLayoutPolicy.badgeRadius, style: .continuous)
                    .fill(PSThemePalette.danger.opacity(0.08))
            }
            .contentShape(RoundedRectangle(cornerRadius: PSLayoutPolicy.badgeRadius, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(action == nil)
        .accessibilityIdentifier(identifier)
    }

    private var failureIcon: some View {
        Image(systemName: failure.isAuthenticationFailure ? "person.crop.circle.badge.exclamationmark" : "exclamationmark.triangle.fill")
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(PSThemePalette.danger)
    }

    private var retryLabel: some View {
        Text(psLocalizedString("common.retry"))
            .psFont(.caption, weight: .semibold)
            .foregroundStyle(PSThemePalette.brandAccent)
            .fixedSize()
    }

    private func compactMessage(title: String) -> Text {
        if failure.detail.isEmpty {
            return Text(title).foregroundColor(PSThemePalette.textPrimary)
        }
        return Text(title)
            .fontWeight(.medium)
            .foregroundColor(PSThemePalette.textPrimary)
            + Text(verbatim: " · ")
                .foregroundColor(PSThemePalette.textSecondary)
            + Text(failure.detail)
                .foregroundColor(PSThemePalette.textSecondary)
    }
}
