import AVFoundation
import SwiftUI
import UIKit

struct RemoteSessionView: View {
    let endpoint: HostEndpoint
    let deviceName: String
    let keepScreenAwake: Bool
    let startImmersive: Bool
    let onExit: () -> Void

    @StateObject private var controller = WebSessionController()
    @State private var isImmersive = false
    @State private var pillDimmed = false
    @State private var shareFileItem: DownloadedFileItem?

    var body: some View {
        ZStack(alignment: .topLeading) {
            AppTheme.background.ignoresSafeArea()

            VStack(spacing: 0) {
                if !isImmersive {
                    nativeToolbar
                }

                if let url = endpoint.url {
                    ZStack {
                        LinkWebViewContainer(
                            url: url,
                            deviceName: deviceName,
                            controller: controller
                        )
                        .ignoresSafeArea(edges: isImmersive ? .all : .bottom)

                        if controller.isLoading && controller.loadError == nil {
                            VStack(spacing: 12) {
                                ProgressView()
                                    .progressViewStyle(.circular)
                                    .tint(AppTheme.accentCyan)
                                    .scaleEffect(1.15)
                                Text("Connecting to \(endpoint.name)…")
                                    .font(.footnote.weight(.medium))
                                    .foregroundStyle(AppTheme.textMuted)
                            }
                            .padding(20)
                            .background(AppTheme.panel.opacity(0.92), in: RoundedRectangle(cornerRadius: 14))
                            .overlay(
                                RoundedRectangle(cornerRadius: 14)
                                    .stroke(AppTheme.border, lineWidth: 1)
                            )
                        }

                        if let errorMessage = controller.loadError {
                            loadErrorOverlay(message: errorMessage)
                        }
                    }
                } else {
                    loadErrorOverlay(message: "Invalid host URL: \(endpoint.urlString)")
                }
            }

            if isImmersive {
                immersiveRestorePill
            }
        }
        .statusBarHidden(isImmersive)
        .preferredColorScheme(.dark)
        .onAppear {
            isImmersive = startImmersive
            schedulePillDim()
            configureAudioSession()
            if keepScreenAwake {
                UIApplication.shared.isIdleTimerDisabled = true
            }
        }
        .onChange(of: isImmersive) { _ in
            schedulePillDim()
        }
        .onDisappear {
            UIApplication.shared.isIdleTimerDisabled = false
            controller.cancelAllPendingChallenges()
        }
        .onReceive(controller.$downloadedFileURL) { newURL in
            if let newURL {
                shareFileItem = DownloadedFileItem(url: newURL)
                controller.downloadedFileURL = nil
            }
        }
        .sheet(item: $controller.pendingTLSChallenge) { challenge in
            TLSTrustPromptSheet(
                challenge: challenge,
                onTrust: { controller.resolvePendingTLSChallenge(trust: true) },
                onCancel: { controller.resolvePendingTLSChallenge(trust: false) }
            )
        }
        .sheet(item: $shareFileItem) { item in
            ActivityShareSheet(activityItems: [item.url])
                .ignoresSafeArea()
        }
    }

    private var nativeToolbar: some View {
        HStack(spacing: 10) {
            Button {
                onExit()
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "chevron.left")
                        .font(.subheadline.weight(.semibold))
                    Text("Hosts")
                        .font(.subheadline.weight(.semibold))
                }
                .foregroundStyle(AppTheme.textPrimary)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(AppTheme.elevated, in: Capsule())
            }
            .buttonStyle(.plain)

            HStack(spacing: 6) {
                Image(systemName: (controller.isSecureConnection || endpoint.tls) ? "lock.shield.fill" : "network")
                    .font(.caption)
                    .foregroundStyle((controller.isSecureConnection || endpoint.tls) ? AppTheme.ok : AppTheme.accentCyan)
                Text(endpoint.name)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(AppTheme.textPrimary)
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Menu {
                Section("Special Keys") {
                    Button("Escape") { controller.sendShortcut(code: "Escape", key: "Escape") }
                    Button("Tab") { controller.sendShortcut(code: "Tab", key: "Tab") }
                    Button("Alt + Tab") { controller.sendShortcut(code: "Tab", key: "Tab", alt: true) }
                    Button("Win / Cmd") { controller.sendShortcut(code: "MetaLeft", key: "Meta", meta: true) }
                }
                Section("Editing & System") {
                    Button("Ctrl + C (Copy)") { controller.sendShortcut(code: "KeyC", key: "c", ctrl: true) }
                    Button("Ctrl + V (Paste)") { controller.sendShortcut(code: "KeyV", key: "v", ctrl: true) }
                    Button("Ctrl + Alt + Del") { controller.sendShortcut(code: "Delete", key: "Delete", ctrl: true, alt: true) }
                    Button("F5 (Refresh)") { controller.sendShortcut(code: "F5", key: "F5") }
                    Button("F11 (Fullscreen)") { controller.sendShortcut(code: "F11", key: "F11") }
                }
                Section("External Keyboard") {
                    Button("Focus Keyboard Input") { controller.focusForKeyboard() }
                }
            } label: {
                Image(systemName: "keyboard")
                    .font(.subheadline)
                    .foregroundStyle(AppTheme.textPrimary)
                    .frame(width: 32, height: 32)
                    .background(AppTheme.elevated, in: Circle())
            }
            .accessibilityLabel("Special Keys")

            Button {
                controller.reload()
            } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.subheadline)
                    .foregroundStyle(AppTheme.textPrimary)
                    .frame(width: 32, height: 32)
                    .background(AppTheme.elevated, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Reload Session")

            Button {
                withAnimation(.easeInOut(duration: 0.2)) {
                    isImmersive = true
                }
            } label: {
                Image(systemName: "arrow.up.left.and.arrow.down.right")
                    .font(.subheadline)
                    .foregroundStyle(AppTheme.textPrimary)
                    .frame(width: 32, height: 32)
                    .background(AppTheme.elevated, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Enter Immersive Fullscreen")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(AppTheme.panel)
        .overlay(alignment: .bottom) {
            Rectangle().fill(AppTheme.border).frame(height: 1)
        }
    }

    private var immersiveRestorePill: some View {
        HStack(spacing: 6) {
            Button {
                pillDimmed = false
                withAnimation(.easeInOut(duration: 0.2)) {
                    isImmersive = false
                }
            } label: {
                Image(systemName: "arrow.down.right.and.arrow.up.left")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(6)
            }
            .accessibilityLabel("Show Toolbar")

            Divider()
                .frame(height: 12)
                .overlay(Color.white.opacity(0.25))

            Button {
                onExit()
            } label: {
                Image(systemName: "xmark")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(6)
            }
            .accessibilityLabel("Disconnect")
        }
        .padding(.horizontal, 5)
        .background(.ultraThinMaterial, in: Capsule())
        .overlay(Capsule().stroke(Color.white.opacity(0.18), lineWidth: 1))
        .opacity(pillDimmed ? 0.35 : 0.92)
        .animation(.easeInOut(duration: 0.25), value: pillDimmed)
        .padding(.leading, 10)
        .padding(.top, 6)
    }

    private func schedulePillDim() {
        pillDimmed = false
        guard isImmersive else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 3.0) {
            if isImmersive {
                pillDimmed = true
            }
        }
    }

    private func loadErrorOverlay(message: String) -> some View {
        VStack(spacing: 16) {
            Image(systemName: "wifi.exclamationmark")
                .font(.system(size: 38))
                .foregroundStyle(AppTheme.warn)

            Text("Unable to Reach Host")
                .font(.headline)
                .foregroundStyle(AppTheme.textPrimary)

            Text(message)
                .font(.footnote)
                .foregroundStyle(AppTheme.textMuted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 320)

            HStack(spacing: 12) {
                Button("Back to Hosts", action: onExit)
                    .buttonStyle(.bordered)
                    .tint(AppTheme.textMuted)

                Button("Retry") {
                    controller.reload()
                }
                .buttonStyle(.borderedProminent)
                .tint(AppTheme.accent)
            }
        }
        .padding(24)
        .background(AppTheme.panel, in: RoundedRectangle(cornerRadius: 16))
        .overlay(
            RoundedRectangle(cornerRadius: 16)
                .stroke(AppTheme.borderStrong, lineWidth: 1)
        )
        .padding(20)
    }

    private func configureAudioSession() {
        do {
            let audio = AVAudioSession.sharedInstance()
            try audio.setCategory(.playback, mode: .default, options: [.mixWithOthers])
            try audio.setActive(true)
        } catch {
            // Audio playback still falls back to system default if session activation fails
        }
    }
}

private struct DownloadedFileItem: Identifiable {
    let id = UUID()
    let url: URL
}

private struct ActivityShareSheet: UIViewControllerRepresentable {
    let activityItems: [Any]

    func makeUIViewController(context: Context) -> UIActivityViewController {
        let vc = UIActivityViewController(activityItems: activityItems, applicationActivities: nil)
        return vc
    }

    func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}
