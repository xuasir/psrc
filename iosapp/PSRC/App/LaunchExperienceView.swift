import SwiftUI

/// 对标 xbxrc LaunchExperienceView：与系统启动背景无缝衔接，居中品牌标志放大淡出。
struct LaunchExperienceView: View {
    var onFinished: (() -> Void)? = nil

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var iconScale: CGFloat = 1
    @State private var overlayOpacity: Double = 1
    @State private var exitStarted = false

    var body: some View {
        GeometryReader { geometry in
            ZStack {
                Color("LaunchBackground")
                PSThemeBackground()

                PSBrandEmblem(size: iconSize(in: geometry.size))
                    .scaleEffect(iconScale)
                    .accessibilityHidden(true)
            }
            .frame(width: geometry.size.width, height: geometry.size.height)
            .opacity(overlayOpacity)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("PSRC")
            .accessibilityAddTraits(.isStaticText)
        }
        .ignoresSafeArea()
        .task {
            try? await Task.sleep(for: .milliseconds(220))
            startExit()
        }
    }

    private func iconSize(in size: CGSize) -> CGFloat {
        let shortSide = min(size.width, size.height)
        return min(176, max(132, shortSide * 0.30))
    }

    private func startExit() {
        guard !exitStarted else { return }
        exitStarted = true

        let duration = reduceMotion ? 0.22 : 0.42
        withAnimation(.easeInOut(duration: duration)) {
            overlayOpacity = 0
            if !reduceMotion {
                iconScale = 6.5
            }
        }

        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(Int(duration * 1_000) + 60))
            onFinished?()
        }
    }
}
