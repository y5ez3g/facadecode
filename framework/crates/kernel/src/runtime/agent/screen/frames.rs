//! MSG-29, MSG-30, MSG-60. The one frame every reader of an agent's screen shares. The actor asks
//! for it at each event, in the order the terminal gave them, and hands it to the readers; it is
//! read from the screen again only once the screen changed.

use std::sync::{Arc, Mutex};

use facade_kernel::interface::reading::Frame;
use facade_screen::{Screen, ScreenView, VisibleCell};

/// Row allocations of frames nobody reads any more, for the next ones.
static STORAGE: Mutex<Vec<ScreenView>> = Mutex::new(Vec::new());

/// Releases the row storage after all managed runs have settled.
pub(in crate::runtime) fn release_view_storage() {
    let idle = std::mem::take(&mut *STORAGE.lock().unwrap());
    drop(idle);
}

/// Keeps a few ordinary frames' row allocations once their last reader let them go.
fn recycle(frame: Arc<Frame>) {
    const RETAINED_VIEWS: usize = 4;
    const RETAINED_VIEW_BYTES: usize = 160 * 1024;

    let Some(frame) = Arc::into_inner(frame) else {
        return;
    };
    let mut view = frame.into_view();
    let bytes = view.rows.capacity() * size_of::<Vec<VisibleCell>>()
        + view.rows.iter().map(Vec::capacity).sum::<usize>() * size_of::<VisibleCell>()
        + view.continues.capacity();
    if bytes <= RETAINED_VIEW_BYTES {
        for row in &mut view.rows {
            row.clear();
        }
        let mut returned = STORAGE.lock().unwrap();
        if returned.len() < RETAINED_VIEWS {
            returned.push(view);
        }
    }
}

/// The last frame taken of one screen, with the screen's revision it was taken at.
#[derive(Default)]
pub(in crate::runtime::agent) struct Frames(Mutex<Option<(u64, Arc<Frame>)>>);

impl Frames {
    /// What `screen` shows now: the frame taken last, where nothing was drawn since.
    pub(in crate::runtime::agent) fn of(&self, screen: &Screen) -> Arc<Frame> {
        let revision = screen.revision();
        let mut last = self.0.lock().unwrap();
        if let Some((taken, frame)) = &*last
            && *taken == revision
        {
            return frame.clone();
        }
        if let Some((_, old)) = last.take() {
            recycle(old);
        }
        let storage = STORAGE.lock().unwrap().pop().unwrap_or_default();
        let frame = Arc::new(Frame::of(screen, storage));
        *last = Some((revision, frame.clone()));
        frame
    }

    /// The screen is another one from here: its revisions say nothing of the last frame.
    pub(super) fn forget(&mut self) {
        if let Some((_, frame)) = self.0.get_mut().unwrap().take() {
            recycle(frame);
        }
    }

    /// Lets a frame go that no reader keeps, so that an agent at rest holds none.
    pub(super) fn rest(&mut self) {
        let last = self.0.get_mut().unwrap();
        if last
            .as_ref()
            .is_some_and(|(_, frame)| Arc::strong_count(frame) == 1)
        {
            self.forget();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MSG-29, MSG-30, MSG-60. Readers between two changes of the screen share one frame, which
    /// later output does not change.
    #[test]
    fn readers_share_one_frame_until_the_screen_changes() {
        let mut screen = Screen::new(10, 2, 0);
        screen.feed(b"first");
        let mut frames = Frames::default();
        let first = frames.of(&screen);
        assert!(Arc::ptr_eq(&first, &frames.of(&screen)));
        frames.rest();
        assert!(
            Arc::ptr_eq(&first, &frames.of(&screen)),
            "a frame a reader keeps is not taken twice"
        );
        screen.feed(b"\rsecond");
        let second = frames.of(&screen);
        assert_eq!((first.line(0), second.line(0)), ("first", "second"));
        drop((first, second));
        frames.rest();
        assert!(frames.0.get_mut().unwrap().is_none());
    }
}
