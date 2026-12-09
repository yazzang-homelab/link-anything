import SwiftUI

struct TLSTrustPromptSheet: View {
    let challenge: CertificateChallengeInfo
    let onTrust: () -> Void
    let onCancel: () -> Void

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    headerBanner

                    if challenge.isFingerprintChanged {
                        warningCard(
                            title: "Certificate Changed",
                            message: "This host previously presented a different certificate. Only proceed if you intentionally regenerated the host certificate."
                        )
                    }

                    VStack(alignment: .leading, spacing: 14) {
                        detailRow(label: "Host", value: "\(challenge.host):\(challenge.port)")
                        Divider().overlay(AppTheme.border)
                        detailRow(label: "Certificate Subject", value: challenge.commonName)
                        Divider().overlay(AppTheme.border)
                        VStack(alignment: .leading, spacing: 6) {
                            Text("SHA-256 Fingerprint")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(AppTheme.textMuted)
                            Text(challenge.sha256Fingerprint)
                                .font(.system(.footnote, design: .monospaced))
                                .foregroundStyle(AppTheme.accentCyan)
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(12)
                                .background(AppTheme.background, in: RoundedRectangle(cornerRadius: 10))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 10)
                                        .stroke(AppTheme.border, lineWidth: 1)
                                )
                        }
                    }
                    .padding(16)
                    .background(AppTheme.panel, in: RoundedRectangle(cornerRadius: 14))
                    .overlay(
                        RoundedRectangle(cornerRadius: 14)
                            .stroke(AppTheme.border, lineWidth: 1)
                    )

                    Text("Link Anything hosts started with --tls use a local self-signed certificate. Trusting saves this SHA-256 fingerprint for \(challenge.host):\(challenge.port); you can revoke it anytime in Settings.")
                        .font(.footnote)
                        .foregroundStyle(AppTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)

                    VStack(spacing: 10) {
                        Button(action: onTrust) {
                            Label("Trust This Host", systemImage: "checkmark.shield.fill")
                                .font(.headline)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 14)
                        }
                        .buttonStyle(.borderedProminent)
                        .tint(challenge.isFingerprintChanged ? AppTheme.warn : AppTheme.accent)

                        Button(role: .cancel, action: onCancel) {
                            Text("Cancel")
                                .font(.headline)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 12)
                        }
                        .buttonStyle(.bordered)
                        .tint(AppTheme.textMuted)
                    }
                }
                .padding(20)
            }
            .background(AppTheme.background.ignoresSafeArea())
            .navigationTitle("Verify Host Certificate")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel", action: onCancel)
                }
            }
        }
        .preferredColorScheme(.dark)
        .interactiveDismissDisabled()
    }

    private var headerBanner: some View {
        HStack(spacing: 14) {
            Image(systemName: challenge.isFingerprintChanged ? "exclamationmark.shield.fill" : "lock.shield.fill")
                .font(.system(size: 30))
                .foregroundStyle(challenge.isFingerprintChanged ? AppTheme.danger : AppTheme.warn)
                .frame(width: 48, height: 48)
                .background(
                    (challenge.isFingerprintChanged ? AppTheme.danger : AppTheme.warn).opacity(0.15),
                    in: RoundedRectangle(cornerRadius: 12)
                )

            VStack(alignment: .leading, spacing: 4) {
                Text(challenge.isFingerprintChanged ? "Host Certificate Changed" : "Self-Signed Certificate")
                    .font(.headline)
                    .foregroundStyle(AppTheme.textPrimary)
                Text("Verify that you recognize this Link Anything host before continuing.")
                    .font(.subheadline)
                    .foregroundStyle(AppTheme.textMuted)
            }
        }
    }

    private func warningCard(title: String, message: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(AppTheme.danger)
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(AppTheme.danger)
                Text(message)
                    .font(.caption)
                    .foregroundStyle(AppTheme.textPrimary)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(AppTheme.danger.opacity(0.14), in: RoundedRectangle(cornerRadius: 12))
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .stroke(AppTheme.danger.opacity(0.45), lineWidth: 1)
        )
    }

    private func detailRow(label: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.caption.weight(.semibold))
                .foregroundStyle(AppTheme.textMuted)
            Text(value)
                .font(.subheadline.weight(.medium))
                .foregroundStyle(AppTheme.textPrimary)
                .textSelection(.enabled)
        }
    }
}
