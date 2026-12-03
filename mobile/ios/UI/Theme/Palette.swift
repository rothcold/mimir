import SwiftUI

struct Palette {
    let dark: Bool
    var navigation: Color { pair(light: 0xD7F3FF, dark: 0x0C202D) }
    var directory: Color { pair(light: 0xC6EBFF, dark: 0x0D202C) }
    var navigationDivider: Color { pair(light: 0xA4CADF, dark: 0x437081) }
    var mapLabel: Color { pair(light: 0x52617A, dark: 0xBDDCE8) }
    var canvas: Color { pair(light: 0xF3FBFF, dark: 0x0B1822) }
    var thread: Color { canvas }
    var panel: Color { pair(light: 0xE3F4FF, dark: 0x112634) }
    var line: Color { pair(light: 0xBDD7E6, dark: 0x294553) }
    var active: Color { pair(light: 0xD8EFFF, dark: 0x153E50) }
    var input: Color { pair(light: 0xFCFDFF, dark: 0x173241) }
    var border: Color { pair(light: 0x758298, dark: 0x678B9E) }
    var title: Color { pair(light: 0x152238, dark: 0xDEE9F0) }
    var body: Color { pair(light: 0x283548, dark: 0xC2D3DF) }
    var secondary: Color { pair(light: 0x495971, dark: 0x94B0C1) }
    var accent: Color { pair(light: 0x005EAE, dark: 0x68DCFF) }
    var actionText: Color { pair(light: 0xF7FAFF, dark: 0x052332) }
    var action: Color { pair(light: 0x005FAF, dark: 0x66DAFF) }
    var actionPressed: Color { pair(light: 0x004784, dark: 0x55C6ED) }
    var error: Color { pair(light: 0x97394C, dark: 0xF2AAB8) }
    var errorSurface: Color { pair(light: 0xFBE7ED, dark: 0x39232D) }
    var warning: Color { pair(light: 0x775018, dark: 0xF2C378) }
    var warningSurface: Color { pair(light: 0xF6F0E4, dark: 0x342B1F) }
    var map: Color { pair(light: 0xEAF8FF, dark: 0x0A2231) }
    var grid: Color { pair(light: 0xD0E7F4, dark: 0x193847) }
    var orbit: Color { pair(light: 0xACCBDE, dark: 0x2B5060) }
    var route: Color { pair(light: 0x7589A4, dark: 0x54B8D8) }
    var waypoint: Color { pair(light: 0x0060AD, dark: 0xEFBE72) }

    private func pair(light: Int, dark: Int) -> Color {
        let rgb = self.dark ? dark : light
        return Color(red: Double((rgb >> 16) & 255) / 255,
                     green: Double((rgb >> 8) & 255) / 255,
                     blue: Double(rgb & 255) / 255)
    }
}
