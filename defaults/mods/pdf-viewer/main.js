import { View, div } from "gpui-kit";
import { PdfViewer } from "herdr-pdf";

export default class PdfPane extends View {
  render() {
    return div().size_full().overflow_hidden().child(PdfViewer.new("document", {}));
  }
}
