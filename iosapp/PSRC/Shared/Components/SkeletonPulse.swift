import SwiftUI

// MARK: - 几何匹配骨架屏（对齐 xbxrc 冷启动零 CLS 几何）

private struct PSSkeletonBar: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isPulsing = false

    let height: CGFloat
    var cornerRadius: CGFloat = PSLayoutPolicy.badgeRadius
    var width: CGFloat? = nil

    var body: some View {
        RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            .fill(PSThemePalette.filterTrack)
            .opacity(reduceMotion ? 0.85 : (isPulsing ? 0.95 : 0.48))
            .frame(maxWidth: width == nil ? .infinity : width, minHeight: height, maxHeight: height)
            .onAppear {
                guard !reduceMotion else { return }
                withAnimation(.easeInOut(duration: 1.05).repeatForever(autoreverses: true)) {
                    isPulsing = true
                }
            }
    }
}

/// 匹配 10pt 圆角选中主机 Hero 卡片 + 动作行 + 双卡 Facts。
struct PSHostHeroSkeleton: View {
    var width: CGFloat = 360

    var body: some View {
        let innerWidth = max(0, width - 48)
        let imageWidth = min(210, max(112, innerWidth * 0.38))

        VStack(alignment: .leading, spacing: 16) {
            PSSkeletonBar(height: 12, width: 170)

            VStack(alignment: .leading, spacing: 16) {
                HStack(alignment: .center, spacing: 20) {
                    VStack(alignment: .leading, spacing: 10) {
                        PSSkeletonBar(height: 12, width: 110)
                        PSSkeletonBar(height: 26, width: 160)
                        PSSkeletonBar(height: 14, width: 96)
                        PSSkeletonBar(height: 12, width: 140)
                        if innerWidth >= 460 {
                            actionRowSkeleton.padding(.top, 6)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    PSSkeletonBar(
                        height: min(180, max(128, imageWidth * 0.96)),
                        cornerRadius: PSLayoutPolicy.cardRadius,
                        width: imageWidth
                    )
                }

                if innerWidth < 460 {
                    actionRowSkeleton
                }
            }
            .padding(24)
            .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)

            if width >= 540 {
                HStack(alignment: .top, spacing: 16) {
                    factCardSkeleton
                    factCardSkeleton
                }
            } else {
                factCardSkeleton
                factCardSkeleton
            }
        }
        .accessibilityHidden(true)
    }

    private var actionRowSkeleton: some View {
        HStack(spacing: 10) {
            PSSkeletonBar(height: 44, cornerRadius: PSLayoutPolicy.rowRadius, width: 128)
            PSSkeletonBar(height: 44, cornerRadius: PSLayoutPolicy.rowRadius, width: 96)
        }
    }

    private var factCardSkeleton: some View {
        VStack(alignment: .leading, spacing: 10) {
            PSSkeletonBar(height: 12, width: 96)
            HStack(spacing: 8) {
                PSSkeletonBar(height: 26, cornerRadius: PSLayoutPolicy.badgeRadius, width: 108)
                PSSkeletonBar(height: 26, cornerRadius: PSLayoutPolicy.badgeRadius, width: 108)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .psSurface(radius: PSLayoutPolicy.heroRadius)
    }
}

/// 匹配 8pt 圆角设置行/主机列表行。
struct PSListRowsSkeleton: View {
    var rowCount: Int = 3

    var body: some View {
        VStack(spacing: PSLayoutPolicy.itemSpacing) {
            ForEach(0..<rowCount, id: \.self) { _ in
                HStack(spacing: 12) {
                    PSSkeletonBar(height: 36, cornerRadius: PSLayoutPolicy.rowRadius, width: 36)
                    VStack(alignment: .leading, spacing: 6) {
                        PSSkeletonBar(height: 14, width: 150)
                        PSSkeletonBar(height: 11, width: 110)
                    }
                    Spacer(minLength: 0)
                    PSSkeletonBar(height: 20, cornerRadius: PSLayoutPolicy.badgeRadius, width: 52)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .frame(minHeight: PSControlMetrics.consoleCardMinHeight)
                .psSurface(radius: PSLayoutPolicy.cardRadius)
            }
        }
        .accessibilityHidden(true)
    }
}

/// 匹配 8pt 圆角双列能力/指标网格。
struct PSMetricGridSkeleton: View {
    var tileCount: Int = 4

    private let columns = [
        GridItem(.adaptive(minimum: 136), spacing: PSLayoutPolicy.groupSpacing)
    ]

    var body: some View {
        LazyVGrid(columns: columns, spacing: PSLayoutPolicy.groupSpacing) {
            ForEach(0..<tileCount, id: \.self) { _ in
                VStack(alignment: .leading, spacing: 10) {
                    PSSkeletonBar(height: 11, width: 72)
                    PSSkeletonBar(height: 22, width: 96)
                    PSSkeletonBar(height: 11, width: 110)
                }
                .padding(14)
                .psSurface(radius: PSLayoutPolicy.cardRadius)
            }
        }
        .accessibilityHidden(true)
    }
}

/// 匹配日志或说明文字段落卡片。
struct PSTextBlockSkeleton: View {
    var lines: Int = 4

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(0..<lines, id: \.self) { index in
                PSSkeletonBar(
                    height: 12,
                    width: index == lines - 1 ? 180 : nil
                )
            }
        }
        .padding(16)
        .psSurface(radius: PSLayoutPolicy.cardRadius)
        .accessibilityHidden(true)
    }
}
