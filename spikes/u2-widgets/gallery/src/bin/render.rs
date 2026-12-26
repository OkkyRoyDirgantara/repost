//! Saves pictures of the example window. `ICED_TEST_BACKEND` selects the
//! renderer (`tiny-skia` or `wgpu`).

use gallery::Gallery;
use gallery::components::Components;
use ui_kit::focus::{self, Move};
use ui_kit::testkit::Harness;

fn main() -> std::io::Result<()> {
    // The same size as the pictures of the mockup, 2000 px wide.
    let scale = 2_000.0 / 1_440.0;
    for dark in [false, true] {
        let theme = if dark { "dark" } else { "light" };
        let mut h = Harness::new(Components::new(dark), (1_060.0, 560.0));
        h.save(format!("out/components-{theme}"), 2.0)?;
        // An open menu keeps the focus, so the selection needs a second picture.
        h.app.menu_open = false;
        h.run(focus::go(Move::To("selected".into())).map(|_| ()));
        h.move_to((470.0, 30.0));
        h.save(format!("out/components-focus-{theme}"), 2.0)?;

        let mut app = Gallery::mockup();
        app.dark = dark;
        app.mock_buttons = true;
        let mut h = Harness::new(app, (1_440.0, 900.0));
        h.save(format!("out/window-{theme}"), scale)?;
    }
    Ok(())
}
