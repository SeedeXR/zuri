import SwiftUI

/// Plays an instance in SwiftUI, on iOS and macOS: advanced each display frame, drawn, where
/// something changed, at the screen's pixels; touches and the mouse go to its state machine; `onEvent` hears its events.
public struct ZuriView: View {
    let instance: ZuriInstance
    let fit: ZuriFit
    let alignment: ZuriAlignment
    let onEvent: (String) -> Void
    @Environment(\.displayScale) private var scale
    @State private var frame = Frame()
    /// (Reset by SwiftUI when the drag ends or is taken away: a scroll view, an edge gesture.)
    @GestureState private var pressing = false

    public init(_ instance: ZuriInstance, fit: ZuriFit = .contain, alignment: ZuriAlignment = .center, onEvent: @escaping (String) -> Void = { _ in }) {
        self.instance = instance
        self.fit = fit
        self.alignment = alignment
        self.onEvent = onEvent
    }

    public var body: some View {
        TimelineView(.animation) { timeline in
            Canvas { context, size in
                let (width, height) = (Int((size.width * scale).rounded()), Int((size.height * scale).rounded()))
                frame.changed = instance.advance(frame.since(timeline.date)) || frame.changed
                let events = instance.pollEvents()
                if !events.isEmpty {
                    // (Told after this frame is drawn: a handler may change what a view shows.)
                    DispatchQueue.main.async { events.forEach(onEvent) }
                }
                if let picture = frame.picture(of: instance, width: width, height: height, fit: fit, alignment: alignment) {
                    context.draw(Image(decorative: picture, scale: scale), in: CGRect(origin: .zero, size: size))
                }
            }
        }
        .gesture(DragGesture(minimumDistance: 0)
            .updating($pressing) { touch, pressing, _ in
                if !pressing {
                    pressing = true
                    frame.pressed = true
                    // (A finger wanders more than a mouse, before it scrolls.)
                    #if os(macOS)
                    instance.setDragThreshold(4 * scale)
                    #else
                    instance.setDragThreshold(10 * scale)
                    #endif
                    pointer(.down, at: touch.location)
                } else {
                    pointer(.move, at: touch.location)
                }
            }
            .onEnded { touch in
                frame.pressed = false
                pointer(.up, at: touch.location)
                #if os(iOS)
                // (A finger does not hover: gone when it lifts, the scene's hovers left.)
                pointer(.exit, at: touch.location)
                #endif
            })
        // A press taken away ends nowhere (no onEnded): it leaves, as the runtime needs for every
        // down. (Told after: onEnded, where the drag did end, may come just after the reset.)
        .onChange(of: pressing) { now in
            if !now {
                DispatchQueue.main.async { leave() }
            }
        }
        .onDisappear { leave() }
        #if os(macOS)
        .onContinuousHover { phase in
            switch phase {
            case .active(let at): pointer(.move, at: at)
            case .ended: pointer(.exit, at: .zero)
            }
        }
        #endif
    }

    /// A press still open leaves.
    private func leave() {
        if frame.pressed {
            frame.pressed = false
            pointer(.exit, at: .zero)
        }
    }

    /// (In pixels of the last render, as the runtime takes them: the view's points times its scale.)
    private func pointer(_ kind: ZuriPointer, at point: CGPoint) {
        instance.pointer(kind, x: point.x * scale, y: point.y * scale)
        frame.changed = true
    }

    /// The time between frames, whether a press is open, and the last picture: a reference, so
    /// writing it in a frame does not make SwiftUI draw again.
    final class Frame {
        var last: Date?
        var pressed = false
        /// Something of the scene has changed since the last picture.
        var changed = true
        private var drawn: (picture: CGImage, of: ZuriInstance, width: Int, height: Int, fit: ZuriFit, alignment: ZuriAlignment)?

        /// The scene's picture: the last one, where nothing changed since.
        func picture(of instance: ZuriInstance, width: Int, height: Int, fit: ZuriFit, alignment: ZuriAlignment) -> CGImage? {
            if !changed, let drawn, drawn.of === instance, (drawn.width, drawn.height, drawn.fit, drawn.alignment) == (width, height, fit, alignment) {
                return drawn.picture
            }
            guard let picture = instance.render(width: width, height: height, fit: fit, alignment: alignment) else { return nil }
            drawn = (picture, instance, width, height, fit, alignment)
            changed = false
            return picture
        }

        func since(_ now: Date) -> Double {
            defer { last = now }
            return last.map { min(max(now.timeIntervalSince($0), 0), 0.1) } ?? 0
        }
    }
}
