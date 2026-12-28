# Workbench design

The pictures in this folder are the target for every UI row. The editable
source is the canvas "Mnemosyne workbench":
https://claude.ai/artifact/AD6ADanWjjCeUbXHiuhonS (private to the owner).
`source/` holds each screen as HTML, with exact sizes and colours.
All names and numbers in the pictures are sample data.

## The idea

Every row in every table stands for a set of objects. Select any row and run
any query on it. The result opens as a new tab. Nothing else is a page.

## Screens

| File | Ledger rows |
|---|---|
| Main, HistogramLight | P2-01, P2-02, P2-08, P2-09, P2-13 |
| Menu | P2-03, P2-18 |
| Overview | P2-07 |
| Suspects (with the AI panel) | P3-01, P3-02, P6-02, P6-03 |
| Dominators | P2-14, P2-15 |
| References | P2-10, P2-11 |
| Paths | P2-17, P2-18, P2-19 |
| Threads | P4-01 to P4-03 |
| OQL | P5-03 |
| Compare | P5-04, P5-05 |
| Palette, Arguments | P2-05 |
| Start | P1-11, P1-13 |
| States | Every screen |

A feature with no picture of its own uses the shared table or tree, the same
toolbar and the same inspector. Do not invent a new layout for it.

## Tokens

| Token | Dark | Light | Use |
|---|---|---|---|
| bg | #141517 | #fafbfb | Page and tables |
| pan | #1b1d20 | #f0f2f3 | Tab strip, inspector, table header, status bar |
| up | #25282c | #ffffff | Menus and dialogs |
| line | #2f3337 | #d9dddf | All borders, 1 px |
| tx | #e8e6e1 | #1b1d1f | Main text |
| mut | #a3a6a9 | #555a5e | Labels |
| dim | #8d9195 | #62676b | Package part of a class name, addresses, null |
| acc | #f0b429 | #855600 | Active tab, links, focus, the one main button |
| sel | #3a3018 | #fbebc2 | Selected rows, highlighted menu item |
| bar | #8f7325 | #e0b040 | Share-of-heap bars |
| bad | #f58a6e | #ad3217 | Errors and leak suspects only |

Type: IBM Plex Sans 13 px for the interface, IBM Plex Mono 12.5 px for class
names, addresses, code and numbers. Bundle the fonts with the app, because it
must work offline. Radius 4 px for controls, 6 px for dialogs. Shadows only on
menus and dialogs.

## Table and tree

- Rows 26 px including the border, header 28 px, cell padding 12 px.
- Text left, numbers right with tabular figures. Sorted column has an arrow.
- Class names: dim package, normal class name. Shorten the package first, in the
  middle, and show the full name in a tooltip.
- Tree indent 18 px a level. Field name first in the label colour, then the object.
- Sizes in MB in histograms. Below 1 MB, write the unit in the cell.
- Not calculated yet: a Calculate button in the cell. An estimate starts with ≥.
- Long lists: a "Show 50 more of N" row in trees, virtual scrolling in tables.
- The status bar always says how many rows are shown out of how many.

## Shell

- Top bar 42 px, tabs 34 px, toolbar 40 px, status bar 26 px. The first data row
  starts within 150 px of the top of the window.
- Inspector 340 px, can be resized from 260 to 560 px and collapsed.
- The AI panel replaces the inspector when open. It is closed by default.
- Below 1280 px the inspector starts collapsed. Above 1920 px the table takes the
  extra width and the inspector grows to 420 px.

## Keyboard

| Key | Action |
|---|---|
| Ctrl K | Command palette |
| Up, Down | Move the selection. Shift extends it, Ctrl+click adds one |
| Right, Left | Open or close a tree row |
| Enter | List the objects behind the row |
| Shift F10 or Menu | Open the row menu |
| G | Paths to GC roots |
| D | Immediate dominators |
| T | Open in dominator tree |
| R | Show retained set |
| Ctrl F | Focus the filter |
| Ctrl C | Copy the selected rows |
| Ctrl Enter | Run the OQL query |
| Ctrl W | Close the tab |
| Escape | Close the menu or dialog, or cancel the running query |

Letter keys work only while a table or tree has the focus. Everything a mouse
can do must also be possible from the keyboard.
