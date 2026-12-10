// The island's Focus filter (System Settings › Focus › a Focus › Focus filters).
//
// Compiled by crates/dyn-focus/build.rs into libdynfocus.a and linked into the
// main binary: the app is always running, so the system calls perform() in our
// process. Rust registers a C callback (dyn_focus_register); every perform()
// and the launch-time read of `.current` hand it five bytes laid out like
// dyn_focus::FocusFilterState: active, cards, peeks, lyrics, sounds
// (255 = the filter leaves it unset; the Studio preset fills it).

import AppIntents
import Foundation

enum IslandCards: String, AppEnum {
    case all
    case important
    case off

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Island cards"
    static let caseDisplayRepresentations: [IslandCards: DisplayRepresentation] = [
        .all: "All",
        .important: "Important only",
        .off: "None",
    ]
}

struct IslandFocusFilter: SetFocusFilterIntent {
    static let title: LocalizedStringResource = "22nd Dynamic"
    static let description: IntentDescription? = IntentDescription(
        "Quiet the island during this Focus. Important cards are agent permission requests, timer done, a meeting starting now and critical battery."
    )

    @Parameter(title: "Island cards")
    var cards: IslandCards?

    @Parameter(title: "Track peeks")
    var peeks: Bool?

    @Parameter(title: "Lyrics")
    var lyrics: Bool?

    @Parameter(title: "Sounds")
    var sounds: Bool?

    var displayRepresentation: DisplayRepresentation {
        let name: String
        switch cards {
        case .some(.all): name = "All cards"
        case .some(.off): name = "No cards"
        default: name = "Important cards only"
        }
        return DisplayRepresentation(title: "Island", subtitle: "\(name)")
    }

    func perform() async throws -> some IntentResult {
        DynFocusBridge.deliver(self)
        return .result()
    }
}

/// The Rust side: one C callback taking a pointer to five bytes.
enum DynFocusBridge {
    typealias Callback = @convention(c) (UnsafeRawPointer) -> Void

    private static let lock = NSLock()
    private static var callback: Callback?

    static func register(_ cb: @escaping Callback) {
        lock.lock()
        callback = cb
        lock.unlock()
        // Changes missed while the app was quit: read the filter once at launch.
        Task {
            let current = try? await IslandFocusFilter.current
            deliver(current)
        }
    }

    static func deliver(_ filter: IslandFocusFilter?) {
        lock.lock()
        let cb = callback
        lock.unlock()
        guard let cb else { return }
        var state = encode(filter)
        withUnsafeBytes(of: &state) { raw in
            if let base = raw.baseAddress {
                cb(base)
            }
        }
    }

    /// (active, cards, peeks, lyrics, sounds); a Focus that ends calls perform()
    /// with every parameter unset, which reads as inactive.
    static func encode(_ f: IslandFocusFilter?) -> (UInt8, UInt8, UInt8, UInt8, UInt8) {
        let unset: UInt8 = 255
        guard let f else { return (0, unset, unset, unset, unset) }
        func flag(_ b: Bool?) -> UInt8 {
            guard let b else { return unset }
            return b ? 1 : 0
        }
        var cards = unset
        switch f.cards {
        case .some(.all): cards = 0
        case .some(.important): cards = 1
        case .some(.off): cards = 2
        case nil: break
        }
        let active: UInt8 = (f.cards != nil || f.peeks != nil || f.lyrics != nil || f.sounds != nil) ? 1 : 0
        return (active, cards, flag(f.peeks), flag(f.lyrics), flag(f.sounds))
    }
}

@_cdecl("dyn_focus_register")
public func dynFocusRegister(_ cb: @escaping @convention(c) (UnsafeRawPointer) -> Void) {
    DynFocusBridge.register(cb)
}
