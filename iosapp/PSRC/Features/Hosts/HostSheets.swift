import SwiftUI

/// 主机登录 PIN 独立子页（支持 Push 导航，消除弹窗承载表单）。
struct ConsolePinSubpageView: View {
    @Environment(\.dismiss) private var dismiss
    let hostID: String
    @Bindable var hostStore: PSRCHostStore
    var streamerMode: Bool = false

    @State private var pinCode: String = ""

    private var host: PSConsoleHost? { hostStore.hosts.first { $0.id == hostID } }

    var body: some View {
        PSPageScroll(spacing: PSLayoutPolicy.groupSpacing, maxWidth: PSLayoutPolicy.readableDetailMaxWidth, includesBottomClearance: false) {
            if let host {
                PSSettingsForm(
                    title: PSRCHostStore.maskedName(host.nickname, model: host.model, enabled: streamerMode),
                    eyebrow: psLocalizedString("console_pin.eyebrow")
                ) {
                    PSInputFieldRow(
                        label: psLocalizedString("console_pin.label"),
                        placeholder: "0000",
                        text: $pinCode,
                        keyboardType: .numberPad
                    )
                    .psSettingsHint(psLocalizedString("console_pin.hint"))
                }

                Button {
                    if hostStore.updateConsoleLoginPin(pinCode, for: host.id) { dismiss() }
                } label: {
                    Text(psLocalizedString("common.save"))
                }
                .buttonStyle(PSPrimaryButtonStyle())

                if let errorKey = hostStore.operationErrorKey {
                    Text(psLocalizedString(errorKey))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.danger)
                }

                if hostStore.consoleLoginPin(for: host.id) != nil {
                    Button {
                        if hostStore.updateConsoleLoginPin(nil, for: host.id) { dismiss() }
                    } label: {
                        Text(psLocalizedString("console_pin.clear"))
                    }
                    .buttonStyle(PSDestructiveButtonStyle(fullWidth: true))
                }
            }
        }
        .psPageToolbar(
            title: psLocalizedString("console_pin.title"),
            showsBack: true,
            presentation: .navigation
        )
        .psThemeCanvas()
        .onAppear {
            if let host { pinCode = hostStore.consoleLoginPin(for: host.id) ?? "" }
        }
    }
}

/// 编辑主机名称独立子页（从主机详情页拆出，避免详情平铺裸输入框）。
struct HostEditInfoSubpageView: View {
    @Environment(\.dismiss) private var dismiss
    let hostID: String
    @Bindable var hostStore: PSRCHostStore

    @State private var name: String = ""

    private var host: PSConsoleHost? { hostStore.hosts.first { $0.id == hostID } }

    var body: some View {
        PSPageScroll(spacing: 20, maxWidth: PSLayoutPolicy.readableDetailMaxWidth, includesBottomClearance: false) {
            if let host {
                PSSettingsForm(title: psLocalizedString("host.edit_info.title")) {
                    PSInputFieldRow(
                        label: psLocalizedString("host.name"),
                        placeholder: host.nickname,
                        text: $name
                    )
                }
                Button(psLocalizedString("common.save")) {
                    let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !trimmed.isEmpty else { return }
                    hostStore.renameHost(trimmed, for: hostID)
                    dismiss()
                }
                .buttonStyle(PSPrimaryButtonStyle())
                .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .psPageToolbar(title: psLocalizedString("host.edit_info.title"), showsBack: true)
        .psThemeCanvas()
        .onAppear { name = host?.nickname ?? "" }
    }
}

/// 连接地址管理独立子页（集中查看与新增局域网/公网/VPN 地址）。
struct HostAddressesSubpageView: View {
    let hostID: String
    @Bindable var hostStore: PSRCHostStore
    let streamerMode: Bool

    @State private var extraAddress: String = ""
    @State private var addressError: String?
    @State private var isValidating = false

    private var host: PSConsoleHost? { hostStore.hosts.first { $0.id == hostID } }

    private func allAddresses(for host: PSConsoleHost) -> [String] {
        var list: [String] = []
        for candidate in [host.lanAddress, host.ipAddress].compactMap({ $0 }) + (host.directAddresses ?? []) {
            let trimmed = candidate.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty && !list.contains(trimmed) { list.append(trimmed) }
        }
        return list
    }

    var body: some View {
        PSPageScroll(spacing: 20, maxWidth: PSLayoutPolicy.readableDetailMaxWidth, includesBottomClearance: false) {
            if let host {
                let saved = allAddresses(for: host)
                PSSettingsForm(title: psLocalizedString("host.addresses.saved_section")) {
                    if saved.isEmpty {
                        Text(psLocalizedString("host.addresses.empty"))
                            .psFont(.subheadline)
                            .foregroundStyle(PSThemePalette.textSecondary)
                            .padding(14)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .psSurface(radius: PSLayoutPolicy.cardRadius)
                    } else {
                        let preferred = host.preferredDirectAddress?.trimmingCharacters(in: .whitespacesAndNewlines)
                        PSSettingsGroup {
                            ForEach(Array(saved.enumerated()), id: \.offset) { index, address in
                                let isDefault = address == preferred
                                HStack(spacing: 8) {
                                    Button {
                                        hostStore.setPreferredDirectAddress(address, for: host.id)
                                    } label: {
                                        HStack(spacing: 12) {
                                            Image(systemName: "network")
                                                .font(.system(size: 16, weight: .regular))
                                                .foregroundStyle(isDefault ? PSThemePalette.brandAccent : PSThemePalette.icon)
                                                .frame(width: 22)
                                            VStack(alignment: .leading, spacing: 2) {
                                                Text(PSRCHostStore.maskSensitive(address, enabled: streamerMode))
                                                    .psFont(.body, weight: isDefault ? .semibold : .medium, monospacedDigits: true)
                                                    .foregroundStyle(PSThemePalette.textPrimary)
                                                Text(
                                                    psLocalizedString(
                                                        isDefault
                                                            ? "host.addresses.default_label"
                                                            : "host.addresses.tap_to_default"
                                                    )
                                                )
                                                .psFont(.caption)
                                                .foregroundStyle(isDefault ? PSThemePalette.brandAccent : PSThemePalette.textSecondary)
                                            }
                                            Spacer(minLength: 8)
                                            if isDefault {
                                                Image(systemName: "checkmark")
                                                    .font(.system(size: 13, weight: .semibold))
                                                    .foregroundStyle(PSThemePalette.brandAccent)
                                            }
                                        }
                                        .padding(.leading, PSLayoutPolicy.rowInset)
                                        .padding(.vertical, 10)
                                        .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
                                        .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)

                                    Button {
                                        hostStore.removeDirectAddress(address, for: host.id)
                                    } label: {
                                        Image(systemName: "trash")
                                            .font(.system(size: 14, weight: .regular))
                                            .foregroundStyle(PSThemePalette.danger)
                                            .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityLabel(psLocalizedString("host.addresses.remove"))
                                }
                                .padding(.trailing, 4)
                            }
                        }
                    }
                }

                if host.isRegistered {
                    PSSettingsForm(title: psLocalizedString("host.addresses.add_section")) {
                        PSInputFieldRow(
                            label: psLocalizedString("host.extra_address"),
                            placeholder: "192.168.1.10",
                            text: $extraAddress
                        )
                        .psSettingsHint(psLocalizedString("host.address.help"))

                        Button(psLocalizedString(isValidating ? "host.validating" : "host.save_address")) {
                            isValidating = true
                            addressError = nil
                            Task {
                                defer { isValidating = false }
                                do {
                                    let address = try await hostStore.validateAddress(extraAddress)
                                    _ = try hostStore.addManualHost(
                                        nickname: host.nickname,
                                        ipAddress: address,
                                        model: host.model,
                                        existingHostID: host.id
                                    )
                                    extraAddress = ""
                                } catch {
                                    addressError = "host.error.address"
                                }
                            }
                        }
                        .buttonStyle(PSPrimaryButtonStyle())
                        .disabled(extraAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isValidating)

                        if let addressError {
                            Text(psLocalizedString(addressError))
                                .psFont(.subheadline)
                                .foregroundStyle(PSThemePalette.danger)
                        }
                    }
                }
            }
        }
        .psPageToolbar(title: psLocalizedString("host.addresses.title"), showsBack: true)
        .psThemeCanvas()
    }
}

/// 合并后的发现候选展示项与账号云端设备展示项。
struct PSDiscoveryCandidateItem: Identifiable, Sendable {
    var id: String { host.id }
    let host: PSConsoleHost
    let hasLAN: Bool
    let hasPSN: Bool
}

struct PSAccountLinkedDeviceItem: Identifiable, Sendable {
    let id: String
    let name: String
    let savedHostID: String?
    let candidateHostID: String
    let remotePlayEnabled: Bool?
}

// MARK: - 通用雕塑输入框行

struct PSInputFieldRow: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let label: String
    let placeholder: String
    @Binding var text: String
    var keyboardType: UIKeyboardType = .default

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label)
                .psFont(.caption, weight: .semibold)
                .foregroundStyle(PSThemePalette.textSecondary)

            TextField(placeholder, text: $text)
                .psFont(.body, monospacedDigits: keyboardType == .numberPad || keyboardType == .numbersAndPunctuation)
                .foregroundStyle(PSThemePalette.textPrimary)
                .keyboardType(keyboardType)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .frame(minHeight: 28)
        }
        .padding(.horizontal, PSLayoutPolicy.rowInset)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
        .background {
            if !inGroupedSurface {
                Color.clear.psSurface(radius: PSLayoutPolicy.rowRadius)
            }
        }
    }
}
