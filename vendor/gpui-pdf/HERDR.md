# Herdr changes to gpui-pdf

This directory contains the MIT-licensed [gpui-pdf 0.8.3](https://crates.io/crates/gpui-pdf/0.8.3)
source from [upstream commit ad6d2ba](https://github.com/packetThrower/gpui-pdf/tree/ad6d2baccc3ba186760dc296bedd438026e4e606).
The published archive has SHA-256
`2938c47b906d7779e4e35a3364a9cec9f62a73c633a63cea374581b0214e9e8a`.
The manifest is the archive's `Cargo.toml.orig`. The workspace uses a
Cargo patch so the viewer shares Herdr's GPUI and its div paint callback.

Search needs the markup feature for text extraction. In `src/lib.rs`
the toolbar hides annotation tools when the host provides no creation
callbacks. Each annotation mode also checks for its callback before
activation. Ordinary text selection, copy and search stay enabled.

The compact toolbar, lower zoom floor and page margins support narrow
splits. `src/navigation.rs` handles Ctrl+wheel and Space+drag on the
document viewport. Search, selection and scrollbar dragging account
for horizontal scroll offsets.

`PdfView::from_bytes` accepts an owned buffer for remote documents. The
toolbar uses the supplied filename. Parsing runs on the same background
path as a local file and never reads that filename from disk.

## Checking an upgrade

Compare the upstream source with `src/lib.rs` and `src/navigation.rs`.
In the Herdr sandbox open a PDF with a text layer from a subfolder in Files.

1. Check that Files follows focus between the PDF folder and the terminal.
2. Zoom in with Ctrl+wheel over a word. Hold Space and drag to both page
   edges, then release Space. Check that the wheel alone scrolls.
3. Press Ctrl+Shift+H and drag across a word. Ctrl+C should copy it.
   Neither annotation tool should appear.
4. Search for a phrase containing a space. Step to a match outside the
   visible area and confirm it scrolls into view.
5. Focus the terminal, zoom over the PDF and verify typing still reaches
   the terminal.
