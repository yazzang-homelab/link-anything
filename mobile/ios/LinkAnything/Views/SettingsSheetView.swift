import SwiftUI
import WebKit

struct SettingsSheetView: View {
    @Binding var deviceName: String
    @Binding var keepScreenAwake: Bool
    @Binding var startImmersive: Bool

    @ObservedObject var certStore: TrustedCertificateStore
    @Environment(\.dismiss) private var dismiss

    @State private var cacheCleared = false
    @State private var confirmRevokeAll = false

    var body: some View {
        NavigationStack {
            List {
                Section("Device Identity") {
                    HStack {
                        Text("Device Name")
                            .foregroundStyle(AppTheme.textPrimary)
                        TextField("iPhone / iPad", text: $deviceName)
                            .multilineTextAlignment(.trailing)
                            .foregroundStyle(AppTheme.accentCyan)
                    }
                }

                Section("Remote Workspace") {
                    Toggle("Keep Screen Awake", isOn: $keepScreenAwake)
                    Toggle("Start in Immersive Fullscreen", isOn: $startImmersive)
                }

                Section {
                    if certStore.certificates.isEmpty {
                        Text("No self-signed host certificates have been trusted yet.")
                            .font(.footnote)
                            .foregroundStyle(AppTheme.textMuted)
                    } else {
                        ForEach(certStore.certificates) { cert in
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    Text(cert.hostKey)
                                        .font(.subheadline.weight(.semibold))
                                        .foregroundStyle(AppTheme.textPrimary)
                                    Spacer()
                                    Text(cert.trustedAt, style: .date)
                                        .font(.caption2)
                                        .foregroundStyle(AppTheme.textMuted)
                                }
                                Text(cert.commonName)
                                    .font(.caption)
                                    .foregroundStyle(AppTheme.textMuted)
                                Text(cert.shortFingerprint)
                                    .font(.system(.caption2, design: .monospaced))
                                    .foregroundStyle(AppTheme.accentCyan)
                            }
                            .padding(.vertical, 2)
                            .swipeActions(edge: .trailing) {
                                Button(role: .destructive) {
                                    certStore.revoke(hostKey: cert.hostKey)
                                } label: {
                                    Label("Revoke", systemImage: "trash")
                                }
                            }
                        }

                        Button(role: .destructive) {
                            confirmRevokeAll = true
                        } label: {
                            Label("Revoke All Trusted Certificates", systemImage: "xmark.shield")
                        }
                    }
                } header: {
                    Text("Trusted Self-Signed Certificates")
                } footer: {
                    Text("Certificates approved when connecting to --tls hosts are pinned by SHA-256 fingerprint.")
                }

                Section("Web Data") {
                    Button {
                        clearWebData()
                    } label: {
                        HStack {
                            Label("Clear Cached Web Data & Sessions", systemImage: "trash")
                            Spacer()
                            if cacheCleared {
                                Image(systemName: "checkmark.circle.fill")
                                    .foregroundStyle(AppTheme.ok)
                            }
                        }
                    }
                }

                Section("About") {
                    HStack {
                        Text("Application")
                        Spacer()
                        Text("Link Anything")
                            .foregroundStyle(AppTheme.textMuted)
                    }
                    HStack {
                        Text("Version")
                        Spacer()
                        Text(appVersionString)
                            .foregroundStyle(AppTheme.textMuted)
                    }
                    HStack {
                        Text("Discovery Protocol")
                        Spacer()
                        Text("_link-anything._tcp")
                            .font(.system(.caption, design: .monospaced))
                            .foregroundStyle(AppTheme.textMuted)
                    }
                }
            }
            .scrollContentBackground(.hidden)
            .background(AppTheme.background.ignoresSafeArea())
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .confirmationDialog(
                "Revoke all trusted self-signed host certificates?",
                isPresented: $confirmRevokeAll,
                titleVisibility: .visible
            ) {
                Button("Revoke All", role: .destructive) {
                    certStore.revokeAll()
                }
                Button("Cancel", role: .cancel) {}
            }
        }
        .preferredColorScheme(.dark)
    }

    private var appVersionString: String {
        let short = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.6.0"
        let build = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "1"
        return "\(short) (\(build))"
    }

    private func clearWebData() {
        let types = WKWebsiteDataStore.allWebsiteDataTypes()
        WKWebsiteDataStore.default().removeData(ofTypes: types, modifiedSince: .distantPast) {
            DispatchQueue.main.async {
                cacheCleared = true
            }
        }
    }
}
