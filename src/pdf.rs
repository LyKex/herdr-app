//! Native child of the shipped pdf-viewer mod. Each mod copy owns one document.
use std::{cell::OnceCell, path::PathBuf, rc::Rc};

use gpui::{Entity, SharedString, Window, div, prelude::*};
use gpui_pdf::{PdfEvent, PdfStyle, PdfView};
use herdr_shell::HostModule;
use serde_json::Value;

use crate::settings::color;

pub(crate) const MOD_NAME: &str = "pdf-viewer";

pub(crate) fn check_location(machine: Option<&str>) -> Result<(), &'static str> {
    if machine.is_some() || crate::wsl::active().is_some() {
        return Err("PDF viewing is only available for local files outside WSL.");
    }
    Ok(())
}

pub(crate) fn module(props: Result<&Value, &'static str>) -> HostModule {
    // The host replaces the copy when its props change. Retain the entity here
    // so that hiding a tab for several frames preserves its scroll and zoom.
    let path = props.and_then(|props| {
        props
            .get("path")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or("Choose a local PDF in Files or provide its absolute path.")
    });
    let pane = OnceCell::new();
    HostModule::new("herdr-pdf").component("PdfViewer", move |_, window, cx| {
        pane.get_or_init(|| cx.new(|cx| PdfPane::new(path.clone(), window, cx)))
            .clone()
            .into_any_element()
    })
}

fn style() -> PdfStyle {
    PdfStyle {
        bg: color("background"),
        border: color("border"),
        placeholder_bg: color("raised"),
        placeholder_fg: color("muted"),
        header_fg: color("foreground"),
        header_muted: color("muted"),
    }
}

fn check_file(path: PathBuf) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("The PDF path must be absolute.".into());
    }
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(path),
        Ok(_) => Err("The PDF path must point to a regular file.".into()),
        Err(err) => Err(format!("Could not open {}. {err}", path.display())),
    }
}

enum PdfPane {
    Message(SharedString),
    Viewer(Entity<PdfView>),
}

impl PdfPane {
    fn new(path: Result<PathBuf, &'static str>, window: &Window, cx: &mut Context<Self>) -> Self {
        let path = match path {
            Ok(path) => path,
            Err(message) => return Self::Message(message.into()),
        };
        // The child must still be alive when we evict its page textures.
        cx.on_release_in(window, |pane, window, cx| {
            if let Self::Viewer(viewer) = pane {
                viewer.update(cx, |pdf, cx| pdf.release(window, cx));
            }
        })
        .detach();

        // Even metadata can block on a mounted filesystem. PdfView handles
        // the actual read, parsing and rendering on its own background tasks.
        cx.spawn(async move |pane, cx| {
            let file = cx
                .background_executor()
                .spawn(async move { check_file(path) })
                .await;
            let _ = pane.update(cx, |pane, cx| {
                *pane = match file {
                    Ok(path) => Self::open(path, cx),
                    Err(message) => Self::Message(message.into()),
                };
                cx.notify();
            });
        })
        .detach();
        Self::Message("Opening PDF…".into())
    }

    fn open(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let viewer = cx.new(|cx| {
            let mut pdf = PdfView::new(path, Rc::new(style), Rc::new(|| 1.0), cx);
            pdf.fit_width(cx);
            pdf
        });
        // PdfView displays read and parse errors itself but expects the host
        // to handle locked documents.
        cx.subscribe(&viewer, |_, _, event, cx| {
            if matches!(event, PdfEvent::LockChanged) {
                cx.notify();
            }
        })
        .detach();
        Self::Viewer(viewer)
    }
}

impl Render for PdfPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let message = match self {
            Self::Message(message) => message.clone(),
            Self::Viewer(viewer) if viewer.read(cx).is_locked() => {
                "This PDF is password protected. Open it in another viewer.".into()
            }
            Self::Viewer(viewer) => return viewer.clone().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(color("background"))
            .text_color(color("foreground"))
            .child(message)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_opens_mirrored_paths_locally() {
        assert!(check_location(Some("build-server")).is_err());
    }

    #[test]
    fn requires_an_absolute_regular_file() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        assert!(check_file(PathBuf::from("relative.pdf")).is_err());
        assert!(check_file(root.clone()).is_err());
        assert!(check_file(root.join("Cargo.toml/missing.pdf")).is_err());
    }

    #[gpui::test]
    fn reports_a_parse_error_and_drops_the_viewer_with_its_pane(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let pane = cx.update(|window, cx| cx.new(|cx| PdfPane::new(Ok(file), window, cx)));
        cx.run_until_parked();
        let viewer = cx.update(|_, cx| {
            let PdfPane::Viewer(viewer) = pane.read(cx) else {
                panic!("expected a PDF viewer for a regular file");
            };
            assert!(viewer.read(cx).load_error().is_some());
            viewer.downgrade()
        });
        cx.update(|_, _| drop(pane));
        assert!(viewer.upgrade().is_none());
    }
}
