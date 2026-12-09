import SwiftUI
import UIKit

struct HostHubView: View {
    @ObservedObject var hostStore: HostStore
    @ObservedObject var bonjour: BonjourDiscoveryService
    @ObservedObject var certStore: TrustedCertificateStore

    @Binding var deviceName: String
    @Binding var keepScreenAwake: Bool
    @Binding var startImmersive: Bool

    let onConnect: (HostEndpoint) -> Void

    @State private var addressInput = ""
    @State private var isProbing = false
    @State private var probeErrorMessage: String?
    @State private var fallbackDirectEndpoint: HostEndpoint?
    @State private var pendingProbeTLS: PendingProbeTLS?
    @State private var showQRScanner = false
    @State private var showSettings = false
    @State private var renameTarget: HostEndpoint?
    @State private var renameText = ""

    private let prober = HostHealthProber()

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    quickConnectCard
                    discoveredLANSection

                    if !hostStore.pinnedHosts.isEmpty {
                        savedHostsSection(title: "Pinned Hosts", hosts: hostStore.pinnedHosts)
                    }

                    if !hostStore.recentHosts.isEmpty {
                        savedHostsSection(title: "Recent Hosts", hosts: hostStore.recentHosts)
                    }

                    gettingStartedCard
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
                .frame(maxWidth: 780)
                .frame(maxWidth: .infinity)
            }
            .background(AppTheme.background.ignoresSafeArea())
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .navigationBarLeading) {
                    HStack(spacing: 10) {
                        Image("LaunchLogo")
                            .resizable()
                            .scaledToFit()
                            .frame(width: 28, height: 28)
                            .clipShape(RoundedRectangle(cornerRadius: 7))

                        Text("Link Anything")
                            .font(.headline.weight(.bold))
                            .foregroundStyle(AppTheme.textPrimary)

                        Text("Studio")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(AppTheme.accentPurple)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 3)
                            .background(AppTheme.accentPurple.opacity(0.16), in: Capsule())
                    }
                }
                ToolbarItem(placement: .navigationBarTrailing) {
                    Button {
                        showSettings = true
                    } label: {
                        Image(systemName: "gearshape.fill")
                            .foregroundStyle(AppTheme.textMuted)
                    }
                    .accessibilityLabel("Settings")
                }
            }
            .sheet(isPresented: $showQRScanner) {
                QRScannerView { payload in
                    addressInput = payload
                    Task { @MainActor in
                        try? await Task.sleep(nanoseconds: 350_000_000)
                        connectFromInput(payload)
                    }
                }
            }
            .sheet(isPresented: $showSettings) {
                SettingsSheetView(
                    deviceName: $deviceName,
                    keepScreenAwake: $keepScreenAwake,
                    startImmersive: $startImmersive,
                    certStore: certStore
                )
            }
            .sheet(item: $pendingProbeTLS) { item in
                TLSTrustPromptSheet(
                    challenge: item.challenge,
                    onTrust: {
                        certStore.trust(item.challenge)
                        let url = item.url
                        let name = item.suggestedName
                        pendingProbeTLS = nil
                        connectVerifiedEndpoint(url: url, name: name, os: .other, version: nil)
                    },
                    onCancel: {
                        pendingProbeTLS = nil
                    }
                )
            }
            .alert("Rename Host", isPresented: Binding(
                get: { renameTarget != nil },
                set: { if !$0 { renameTarget = nil } }
            )) {
                TextField("Display name", text: $renameText)
                Button("Cancel", role: .cancel) { renameTarget = nil }
                Button("Save") {
                    if let target = renameTarget {
                        hostStore.rename(target, to: renameText)
                    }
                    renameTarget = nil
                }
            }
        }
        .preferredColorScheme(.dark)
        .onAppear {
            if bonjour.status == .idle {
                bonjour.start()
            }
        }
    }

    private var quickConnectCard: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Connect to Host")
                        .font(.headline)
                        .foregroundStyle(AppTheme.textPrimary)
                    Text("LAN URL, Tailscale IP, MagicDNS hostname, or QR code")
                        .font(.caption)
                        .foregroundStyle(AppTheme.textMuted)
                }
                Spacer()
                Button {
                    showQRScanner = true
                } label: {
                    Label("Scan QR", systemImage: "qrcode.viewfinder")
                        .font(.subheadline.weight(.semibold))
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                }
                .buttonStyle(.borderedProminent)
                .tint(AppTheme.accent)
            }

            HStack(spacing: 10) {
                TextField("desktop.local:8484 or https://host:8484", text: $addressInput)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                    .submitLabel(.go)
                    .onSubmit {
                        connectFromInput(addressInput)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 11)
                    .background(AppTheme.background, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .stroke(AppTheme.borderStrong, lineWidth: 1)
                    )
                    .foregroundStyle(AppTheme.textPrimary)

                Button {
                    connectFromInput(addressInput)
                } label: {
                    Group {
                        if isProbing {
                            ProgressView()
                                .tint(.white)
                        } else {
                            Text("Connect")
                                .font(.subheadline.weight(.semibold))
                        }
                    }
                    .frame(minWidth: 74, minHeight: 42)
                }
                .buttonStyle(.borderedProminent)
                .tint(AppTheme.accent)
                .disabled(isProbing || addressInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }

            if let probeErrorMessage {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundStyle(AppTheme.warn)
                            .font(.footnote)
                        Text(probeErrorMessage)
                            .font(.caption)
                            .foregroundStyle(AppTheme.textPrimary)
                    }
                    if let fallbackDirectEndpoint {
                        Button("Open Directly Anyway") {
                            openEndpoint(fallbackDirectEndpoint)
                        }
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(AppTheme.accentCyan)
                    }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(AppTheme.warn.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .stroke(AppTheme.warn.opacity(0.35), lineWidth: 1)
                )
            }
        }
        .padding(16)
        .background(AppTheme.panel, in: RoundedRectangle(cornerRadius: 16))
        .overlay(
            RoundedRectangle(cornerRadius: 16)
                .stroke(AppTheme.border, lineWidth: 1)
        )
    }

    private var discoveredLANSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Label("Nearby LAN Hosts", systemImage: "antenna.radiowaves.left.and.right")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(AppTheme.textPrimary)

                if bonjour.status == .browsing {
                    ProgressView()
                        .scaleEffect(0.75)
                        .tint(AppTheme.accentCyan)
                }

                Spacer()

                Button {
                    bonjour.refresh()
                } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(AppTheme.accentCyan)
                }
                .buttonStyle(.plain)
            }

            if bonjour.status == .permissionDenied {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Local Network permission is off.")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(AppTheme.warn)
                    Text("Enable Local Network in Settings so Link Anything can automatically discover hosts on Wi-Fi.")
                        .font(.caption)
                        .foregroundStyle(AppTheme.textMuted)
                    Button("Open Settings") {
                        if let url = URL(string: UIApplication.openSettingsURLString) {
                            UIApplication.shared.open(url)
                        }
                    }
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(AppTheme.accentCyan)
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(AppTheme.panel, in: RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(AppTheme.warn.opacity(0.35), lineWidth: 1))
            } else if bonjour.discoveredHosts.isEmpty {
                HStack(spacing: 12) {
                    Image(systemName: "wifi")
                        .foregroundStyle(AppTheme.textMuted)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Scanning for _link-anything._tcp hosts…")
                            .font(.subheadline)
                            .foregroundStyle(AppTheme.textPrimary)
                        Text("Make sure your desktop host is running on the same Wi-Fi, or enter a Tailscale address above.")
                            .font(.caption)
                            .foregroundStyle(AppTheme.textMuted)
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(AppTheme.panel, in: RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(AppTheme.border, lineWidth: 1))
            } else {
                VStack(spacing: 8) {
                    ForEach(bonjour.discoveredHosts) { host in
                        hostRowButton(host: host, isSaved: false)
                    }
                }
            }
        }
    }

    private func savedHostsSection(title: String, hosts: [HostEndpoint]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(AppTheme.textPrimary)

            VStack(spacing: 8) {
                ForEach(hosts) { host in
                    hostRowButton(host: host, isSaved: true)
                        .contextMenu {
                            Button {
                                hostStore.togglePin(host)
                            } label: {
                                Label(host.pinned ? "Unpin" : "Pin Host", systemImage: host.pinned ? "pin.slash" : "pin")
                            }
                            Button {
                                renameTarget = host
                                renameText = host.name
                            } label: {
                                Label("Rename", systemImage: "pencil")
                            }
                            Button(role: .destructive) {
                                hostStore.remove(host)
                            } label: {
                                Label("Remove", systemImage: "trash")
                            }
                        }
                }
            }
        }
    }

    private func hostRowButton(host: HostEndpoint, isSaved: Bool) -> some View {
        Button {
            openEndpoint(host)
        } label: {
            HStack(spacing: 12) {
                Image(systemName: host.os.sfSymbol)
                    .font(.title3)
                    .foregroundStyle(AppTheme.accentCyan)
                    .frame(width: 40, height: 40)
                    .background(AppTheme.elevated, in: RoundedRectangle(cornerRadius: 10))

                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(host.name)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(AppTheme.textPrimary)
                            .lineLimit(1)

                        if host.pinned {
                            Image(systemName: "pin.fill")
                                .font(.caption2)
                                .foregroundStyle(AppTheme.accentPurple)
                        }

                        if host.tls {
                            Image(systemName: "lock.shield.fill")
                                .font(.caption2)
                                .foregroundStyle(AppTheme.ok)
                        }
                    }

                    Text(host.displayAddress)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(AppTheme.textMuted)
                        .lineLimit(1)
                }

                Spacer()

                VStack(alignment: .trailing, spacing: 3) {
                    if let version = host.version {
                        Text("v\(version)")
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(AppTheme.textMuted)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(AppTheme.elevated, in: Capsule())
                    }
                    if isSaved, let date = host.lastConnectedAt {
                        Text(date, style: .relative)
                            .font(.caption2)
                            .foregroundStyle(AppTheme.textMuted)
                    }
                }

                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(AppTheme.textMuted)
            }
            .padding(12)
            .background(AppTheme.panel, in: RoundedRectangle(cornerRadius: 14))
            .overlay(
                RoundedRectangle(cornerRadius: 14)
                    .stroke(AppTheme.border, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }

    private var gettingStartedCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("How to Connect", systemImage: "sparkles")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(AppTheme.textPrimary)

            stepRow(number: "1", text: "Launch Link Anything on your Mac, Windows, or Linux host computer.")
            stepRow(number: "2", text: "Tap a nearby LAN host above, scan its QR code, or enter its LAN / Tailscale URL.")
            stepRow(number: "3", text: "Enter the 10-digit pairing code displayed on your host to start remote desktop, file transfer, and video streaming.")
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(AppTheme.panel.opacity(0.72), in: RoundedRectangle(cornerRadius: 16))
        .overlay(
            RoundedRectangle(cornerRadius: 16)
                .stroke(AppTheme.border, lineWidth: 1)
        )
    }

    private func stepRow(number: String, text: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Text(number)
                .font(.caption.weight(.bold))
                .foregroundStyle(.white)
                .frame(width: 20, height: 20)
                .background(AppTheme.accent, in: Circle())
            Text(text)
                .font(.caption)
                .foregroundStyle(AppTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func connectFromInput(_ raw: String) {
        probeErrorMessage = nil
        fallbackDirectEndpoint = nil

        guard let parsed = HostInputParser.parse(raw) else {
            probeErrorMessage = "Enter a valid host address (e.g., desktop.local:8484 or https://host:8484)."
            return
        }

        isProbing = true
        Task {
            let result = await prober.probe(parsed)
            await MainActor.run {
                isProbing = false
                switch result {
                case .reachable(let url, let health):
                    connectVerifiedEndpoint(
                        url: url,
                        name: parsed.suggestedName,
                        os: HostOS(rawInsensitive: health.os),
                        version: health.version
                    )
                case .tlsApprovalRequired(let url, let challenge):
                    pendingProbeTLS = PendingProbeTLS(
                        url: url,
                        suggestedName: parsed.suggestedName,
                        challenge: challenge
                    )
                case .unreachable(let reason):
                    probeErrorMessage = "Health check failed: \(reason)"
                    let directURL = parsed.explicitScheme ? parsed.primaryURL : (parsed.fallbackURL ?? parsed.primaryURL)
                    fallbackDirectEndpoint = HostEndpoint(
                        name: parsed.suggestedName,
                        urlString: directURL.absoluteString
                    )
                }
            }
        }
    }

    private func connectVerifiedEndpoint(url: URL, name: String, os: HostOS, version: String?) {
        let endpoint = HostEndpoint(
            name: name,
            urlString: url.absoluteString,
            os: os,
            version: version,
            tls: url.scheme?.lowercased() == "https"
        )
        openEndpoint(endpoint)
    }

    private func openEndpoint(_ endpoint: HostEndpoint) {
        probeErrorMessage = nil
        fallbackDirectEndpoint = nil
        hostStore.recordConnection(endpoint)
        onConnect(endpoint)
    }
}

private struct PendingProbeTLS: Identifiable {
    let id = UUID()
    let url: URL
    let suggestedName: String
    let challenge: CertificateChallengeInfo
}
