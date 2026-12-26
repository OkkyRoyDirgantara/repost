//! Saves pictures of every catalog page and of the example window, in both
//! themes, without opening a window. `ICED_TEST_BACKEND` selects the renderer
//! (`tiny-skia` or `wgpu`). The pictures go to the `out` folder of the crate.

use api_ui_kit::testkit::Harness;
use gallery::Gallery;
use gallery::catalog::{Catalog, Page};

fn main() -> std::io::Result<()> {
    // The same size as the pictures of the mockup, 2000 px wide.
    let scale = 2_000.0 / 1_440.0;
    for dark in [false, true] {
        let theme = if dark { "dark" } else { "light" };
        for page in Page::ALL {
            let mut h = Harness::new(Catalog::new(page, dark), page.size());
            h.save(
                gallery::out(&format!("catalog-{}-{theme}", page.name())),
                2.0,
            )?;
        }
        let mut app = Gallery::mockup();
        app.dark = dark;
        app.mock_buttons = true;
        let mut h = Harness::new(app, (1_440.0, 900.0));
        h.save(gallery::out(&format!("window-{theme}")), scale)?;
    }
    Ok(())
}
