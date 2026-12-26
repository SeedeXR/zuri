import SwiftUI
import Zuri

/// What UITests drags in: two lists, one from a scene that scrolls itself, one from one that does
/// not, and what the scenes say of it.
@main struct ListApp: App {
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 20) {
                Example(name: "scroll", size: CGSize(width: 160, height: 240), says: "scrolled")
                Example(name: "button", size: CGSize(width: 320, height: 160), says: "clicks")
            }
        }
    }
}

struct Example: View {
    let name: String
    let size: CGSize
    let says: String
    @State private var scene: ZuriInstance?

    var body: some View {
        VStack {
            TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                Text(verbatim: "\(scene?.number(says) ?? -1)").accessibilityIdentifier("\(name) says")
            }
            ScrollView {
                if let scene {
                    ZuriView(scene).frame(width: size.width, height: size.height)
                        .accessibilityElement().accessibilityIdentifier(name)
                }
                Color.gray.frame(width: 320, height: 1500)
            }
            .frame(height: 260)
        }
        .task {
            let url = Bundle.main.url(forResource: name, withExtension: "zur", subdirectory: "Fixtures")!
            scene = try? ZuriInstance(file: ZuriFile(data: Data(contentsOf: url)))
        }
    }
}
