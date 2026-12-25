import SwiftUI
import UIKit

/// The UIKit view the Fabric component shows: the Swift package's ZuriView, hosted, its instance
/// made from the props and driven by the component's commands.
@objc(ZuriRNView)
public final class ZuriRNView: UIView {
    /// Hears the events the scene fires.
    @objc public var onEvent: ((String) -> Void)?
    private var host: UIHostingController<AnyView>?
    private var instance: ZuriInstance?
    private var data = "", artboard = 0, layout = 0

    /// The props: the file's bytes (base64), its artboard, the fit and alignment. A new file or
    /// artboard is a new instance; a new layout, the same one drawn so.
    @objc public func update(data: String, artboard: Int, layout: Int) {
        let made = data != self.data || artboard != self.artboard
        (self.data, self.artboard, self.layout) = (data, artboard, layout)
        if made {
            instance = Data(base64Encoded: data, options: .ignoreUnknownCharacters).flatMap { try? ZuriFile(data: $0) }.flatMap { try? ZuriInstance(file: $0, artboard: artboard) }
        }
        show()
    }

    private func show() {
        guard let instance else {
            host?.view.removeFromSuperview()
            host = nil
            return
        }
        // (Clamped: JS may send anything; Swift would stop the app on a negative.)
        let fit = ZuriFit(rawValue: UInt32(clamping: layout & 0xff)) ?? .contain
        let alignment = ZuriAlignment(rawValue: UInt32(clamping: layout >> 8)) ?? .center
        // (A new view of the instance: SwiftUI keeps its frame clock where the view is the same.)
        // (The whole view, the screen's safe area not taken off: the component's layout is React's.)
        let view = AnyView(ZuriView(instance, fit: fit, alignment: alignment) { [weak self] name in self?.onEvent?(name) }.id(ObjectIdentifier(instance)).ignoresSafeArea())
        if let host {
            host.rootView = view
        } else {
            let made = UIHostingController(rootView: view)
            made.view.backgroundColor = .clear
            made.view.frame = bounds
            made.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            addSubview(made.view)
            host = made
        }
    }

    @objc public func fire(_ name: String) { instance?.fire(name) }
    @objc public func setNumber(_ name: String, value: Double) { instance?.set(name, number: Float(value)) }
    @objc public func setString(_ name: String, value: String) { instance?.set(name, string: value) }
    @objc public func setColor(_ name: String, argb: Int32) { instance?.set(name, color: UInt32(bitPattern: argb)) }

    /// A pointer's event at (x, y) in points: in pixels of the last render, as the runtime takes it.
    @objc public func pointer(_ kind: Int, x: Double, y: Double) {
        let scale = window?.screen.scale ?? UIScreen.main.scale
        instance?.pointer(ZuriPointer(rawValue: UInt32(clamping: kind)) ?? .move, x: x * scale, y: y * scale)
    }
}
