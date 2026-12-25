import PhotosUI
import SwiftUI

private let presenceEverySeconds = 3.0

private enum Presented: Identifiable {
    case pairing, code, send, text, link, source

    var id: Self { self }
}

enum Place: Hashable {
    case home, history, settings
}

@main
struct SolferryApp: App {
    @State private var engine = Engine()
    @AppStorage("onboarded") private var onboarded = false
    @AppStorage(Appearance.key) private var appearance = Appearance.system
    @State private var staged: [URL] = []

    var body: some Scene {
        WindowGroup {
            Group {
                if onboarded { RootView(staged: $staged) } else { OnboardingScreen { onboarded = true } }
            }
            // Files can arrive before onboarding is done. They wait for the send sheet.
            .onOpenURL { url in
                if url.scheme == "solferry" { staged += Outbox.shared(url) } else if !staged.contains(url) { staged.append(url) }
            }
            .environment(engine)
            .themed()
            .preferredColorScheme(appearance.scheme)
        }
    }
}

private struct RootView: View {
    @Environment(Engine.self) private var engine
    @Environment(\.scenePhase) private var phase
    @State private var place = Place.home
    @State private var pairing = false
    @State private var sending = false
    @Binding var staged: [URL]
    @State private var target: PairedDevice?
    @State private var texting: PairedDevice?
    @State private var choosing = false
    @State private var source: Source?
    @State private var browsing = false
    @State private var browsingPhotos = false
    @State private var photos: [PhotosPickerItem] = []

    var body: some View {
        TabView(selection: $place) {
            NavigationStack { HomeScreen(pick: pick) { texting = $0 } }
            .tabItem { Label { Text("Transfer") } icon: { Image(decorative: Glyph.home.rawValue).renderingMode(.template) } }
            .tag(Place.home)
            NavigationStack { HistoryScreen() }
                .tabItem { Label { Text("History") } icon: { Image(decorative: Glyph.history.rawValue).renderingMode(.template) } }
                .tag(Place.history)
            NavigationStack { SettingsScreen() }
                .tabItem { Label { Text("Settings") } icon: { Image(decorative: Glyph.settings.rawValue).renderingMode(.template) } }
                .tag(Place.settings)
        }
        .environment(\.addDevice) { pairing = true }
        .sensoryFeedback(.selection, trigger: place)
        .onAppear { ToastWindow.show(engine) }
        .sheet(item: presented, onDismiss: openSource) { sheet in
            switch sheet {
            case .pairing: PairingScreen()
            case .code: AddDeviceScreen()
            case .send: SendScreen(files: $staged)
            case .text: if let texting { TextScreen(device: texting) }
            case .link: if let link = engine.state.link { LinkScreen(link: link) }
            case .source: SourceScreen { source = $0 }
            }
        }
        .fileImporter(isPresented: $browsing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            if case let .success(urls) = result { deliver(urls) }
        }
        .photosPicker(isPresented: $browsingPhotos, selection: $photos, matching: nil)
        .onChange(of: photos) { _, picked in loadPhotos(picked) }
        .onChange(of: staged, initial: true) { _, files in if !files.isEmpty { sending = true } }
        .onChange(of: engine.state.pairedCount) { goHome() }
        .onChange(of: engine.state.asking) { before, now in if now > before { goHome() } }
        .onChange(of: phase, initial: true) { _, now in
            engine.sceneChanged(active: now == .active)
            if now == .background { engine.leaveUnlessStaying() }
        }
        .task(id: phase) {
            while phase == .active, !Task.isCancelled {
                engine.bridge.checkPresence()
                try? await Task.sleep(for: .seconds(presenceEverySeconds))
            }
        }
    }

    /// One sheet at a time, and a device asking to pair goes ahead of the others.
    private var presented: Binding<Presented?> {
        Binding {
            let state = engine.state
            if !state.pairings.isEmpty || state.pairingCode != nil { return .pairing }
            if pairing { return .code }
            if texting != nil { return .text }
            if state.link != nil { return .link }
            if choosing { return .source }
            return sending ? .send : nil
        } set: { value in
            guard value == nil else { return }
            if !engine.state.pairings.isEmpty || engine.state.pairingCode != nil {
                engine.closePairing()
            } else if pairing {
                pairing = false
            } else if texting != nil {
                texting = nil
            } else if engine.state.link != nil {
                engine.bridge.stopLink()
            } else if choosing {
                choosing = false
            } else {
                sending = false
                Outbox.discard(staged)
                staged = []
            }
        }
    }

    /// Pickers wait for the source sheet to leave, since one sheet can't open over another.
    private func openSource() {
        switch source {
        case .photos: browsingPhotos = true
        case .files: browsing = true
        case nil: break
        }
        source = nil
    }

    private func goHome() {
        place = .home
        pairing = false
    }

    private func pick(_ device: PairedDevice?) {
        target = device
        choosing = true
    }

    private func deliver(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        if let target {
            engine.send(urls, to: [target.identity.id])
        } else {
            staged += urls
        }
    }

    private func loadPhotos(_ picked: [PhotosPickerItem]) {
        guard !picked.isEmpty else { return }
        photos = []
        Task {
            var urls: [URL] = []
            for item in picked {
                if let media = try? await item.loadTransferable(type: PickedMedia.self) { urls.append(media.url) }
            }
            if urls.count < picked.count { engine.toastFailure(String(localized: "Some photos couldn't be loaded")) }
            deliver(urls)
        }
    }
}
