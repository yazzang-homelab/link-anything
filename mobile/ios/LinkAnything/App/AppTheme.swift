import SwiftUI

enum AppTheme {
    // Obsidian Dark — matching Link Anything Studio Edition web theme
    static let background = Color(red: 0.035, green: 0.043, blue: 0.063)       // #090b10
    static let surfaceAlt = Color(red: 0.055, green: 0.067, blue: 0.094)       // #0e1118
    static let panel = Color(red: 0.075, green: 0.090, blue: 0.133)            // #131722
    static let elevated = Color(red: 0.102, green: 0.125, blue: 0.188)         // #1a2030
    static let border = Color.white.opacity(0.09)
    static let borderStrong = Color.white.opacity(0.16)

    static let textPrimary = Color(red: 0.945, green: 0.961, blue: 0.976)      // #f1f5f9
    static let textMuted = Color(red: 0.580, green: 0.639, blue: 0.722)        // #94a3b8

    static let accent = Color(red: 0.388, green: 0.400, blue: 0.945)           // #6366f1
    static let accentCyan = Color(red: 0.220, green: 0.741, blue: 0.973)       // #38bdf8
    static let accentPurple = Color(red: 0.659, green: 0.333, blue: 0.969)     // #a855f7

    static let ok = Color(red: 0.133, green: 0.773, blue: 0.369)               // #22c55e
    static let warn = Color(red: 0.961, green: 0.620, blue: 0.043)             // #f59e0b
    static let danger = Color(red: 0.937, green: 0.267, blue: 0.267)           // #ef4444

    static let brandGradient = LinearGradient(
        colors: [accentCyan, accent, accentPurple],
        startPoint: .topLeading,
        endPoint: .bottomTrailing
    )
}
