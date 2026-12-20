# Markdown rendering

Source: `egui_commonmark` 0.24.0 from crates.io. The parser's container
and event methods live in separate modules. The application uses the
original backend with image and network loaders disabled.

Upstream collects a quote up to the first closing quote, even when that
tag closes a nested quote. It also parses alert titles inside lists,
which can discard the list start and panic on the next item. Finally,
a table in a quote can capture all the following paragraphs.

The local renderer collects balanced quotes and keeps table and list
handling inside the quote. The renderer and search use `AlertPrefix`
to recognize titles only in an opening paragraph and exclude image alt
text. Nested images, links and breaks in alt text stay in
the outer image's tooltip. This preserves the surrounding link and keeps
hidden text out of the rendered labels.

List numbers and footnote names reserve at least the width of their
rendered text. The backend's fixed four-space width could place the
start of a long label and its search highlight outside the viewport.

Definition lists indent each definition before rendering its contents.
In a tight list the first event can be text, so indenting after that
event separated adjacent styled fragments and displaced highlights.
Items, quotes and footnotes keep their own paragraph breaks and list
state. After a sublist, the parent item resumes at its text column.

Regression tests live in the text viewer's Markdown search tests.
Recheck these cases when updating the dependency.
