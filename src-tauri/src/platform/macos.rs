//! Native layout of the shell and site webviews on macOS.
//!
//! wry positions child webviews relative to their superview's full frame,
//! which on some windows also covers the title bar, so both views ended up
//! partly under it. Here we place them inside the window's
//! `contentLayoutRect` (the area below the title bar), in the superview's own
//! coordinates, and set autoresizing masks so AppKit keeps them in place
//! while the window is being resized.

use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use tauri::{Runtime, Webview};

pub enum Placement {
    /// The whole visible content area.
    Full,
    /// Below a top bar of this many points.
    BelowTopBar(f64),
}

pub fn place<R: Runtime>(webview: &Webview<R>, placement: Placement) {
    let label = webview.label().to_string();
    let res = webview.with_webview(move |pw| unsafe {
        let view = &*(pw.inner() as *const NSView);
        let (Some(parent), Some(window)) = (view.superview(), view.window()) else {
            return;
        };
        let visible = parent.convertRect_fromView(window.contentLayoutRect(), None);
        let flipped = parent.isFlipped();
        let frame = match placement {
            Placement::Full => visible,
            Placement::BelowTopBar(bar) => {
                let height = (visible.size.height - bar).max(0.0);
                let y = if flipped { visible.origin.y + bar } else { visible.origin.y };
                NSRect::new(NSPoint::new(visible.origin.x, y), NSSize::new(visible.size.width, height))
            }
        };
        view.setFrame(frame);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        if cfg!(debug_assertions) {
            log::info!(
                "native layout {label}: parent {:.0}x{:.0} flipped={flipped}, visible y={:.0} h={:.0}, frame y={:.0} h={:.0}",
                parent.frame().size.width,
                parent.frame().size.height,
                visible.origin.y,
                visible.size.height,
                frame.origin.y,
                frame.size.height,
            );
        }
    });
    if let Err(e) = res {
        log::warn!("native layout failed: {e}");
    }
}
