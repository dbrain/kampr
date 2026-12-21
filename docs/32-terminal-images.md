# 32 — Pictures in a terminal: kitty graphics in Kampr sessions

A program in a Kampr session can draw a picture the way it would in Ghostty or kitty, and every
viewer shows it: the web and phone clients, the desktop app and `kampr`'s terminal client. What
started it: Claude Code 2.1.353 draws an attached image as a thumbnail in Ghostty and kitty, and
under Kampr it drew nothing.

## What Claude Code does, measured

Run under a pty that answered as Ghostty does (2026-12-21, Claude Code 2.1.353):

- **It decides at startup, on two answers.** It asks `CSI >0q` (XTVERSION) and sends
  `ESC _Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA ESC \` . Images are on only when the graphics query is
  answered `OK` **and** XTVERSION names `ghostty …` or `kitty(…)`. Its log says why:
  `kittyGraphics=no (probe: graphics reply OK, terminal kampr 0.1.188)`. `Ghostty 1.4.0`,
  `WezTerm`, `tmux`, `kampr kitty` and `kitty(kampr …)` all fail; any answer that starts
  `ghostty ` passes. `TERM_PROGRAM` and `CLAUDE_CODE_IMAGE_THUMBNAILS` change nothing.
- **It draws with Unicode placeholders**, never a direct placement:
  `a=T,U=1,q=2,f=100,i=<id>,c=17,r=8,p=1,m=1` and PNG base64 in 4096-byte chunks, then
  `a=p,U=1,q=2,i=<id>,c=17,r=8,p=1`, then cells of `U+10EEEE` whose 24-bit foreground is the
  image id and whose two combining marks are the row and the column. `a=d,d=I,i=<id>,q=2` frees one.
- **It asks `CSI 16t`** for the cell's size in pixels, and sends a **thumbnail** sized to its box at
  that cell, never the picture: a 4000×3000 paste in a 21×8 box went as 171×128 at 8×16 and
  341×256 at 16×32 (2026-12-21). The box is its own choice either way.
- **Only an attached picture is drawn** (`[Image #1]`); a picture the Read tool returns is not.

## The node

The node is the terminal, so it answers as one that can draw:

| Question | Answer |
|---|---|
| `ESC _G…a=q…` | `ESC _Gi=<id>;OK ESC \` when the payload decodes, kitty's error otherwise; `q` as kitty has it |
| XTVERSION | `ghostty (kampr <version>)`: the only name Claude Code accepts, and it still says what this is |
| `CSI 16t` / `CSI 14t` | a nominal cell of 16×32 px, and the screen at that cell: a phone's cell is about that many device pixels, so a thumbnail drawn for it is not stretched |

Every viewer has its own cell size, so the nominal one only sets the picture's shape; each client
fits the picture into its box and centres it, as kitty does for a placeholder.

**What the node keeps.** `APC` never reaches an emulator (vte drops it whole), so `Screen::feed`
scans for `ESC _G` itself and ends a piece at each one, as it does at a query. It takes
every transmission kitty has: inline (`t=d`), a file (`t=f`), a temporary file (`t=t`) and shared
memory (`t=s`, `/dev/shm` on Linux; refused on macOS, where shared memory has no path), in formats
`f=100`, `f=24`, `f=32` and `o=z`, chunked with `m=1`. A temporary file or shared memory is the
terminal's to delete once read, and kitty deletes a temporary file only in a temporary directory
and with `tty-graphics-protocol` in its name; the node keeps that rule. When `kampr attach` hosts
the session its terminal reads the same bytes and deletes the file itself, so the node leaves it,
as it leaves that terminal the queries (`live.rs` `spend`). Bytes replayed after a restart delete
nothing. Each picture is kept as a PNG with its box
(`c`×`r`) in `<state>/graphics/<session>/`: on disk, because a session's own directory is under
`/run` and so in RAM, and outside the log, so it outlives log trimming and a node restart. A session keeps at most 64 MiB, the oldest image going first, and its pictures go when it
does.

**A picture is not text.** Copy, find, history and output search read a placeholder cell as the
space it takes, on the node and in every client.

**A direct placement becomes placeholders.** `a=T` or `a=p` without `U=1` (what `kitten icat`,
yazi and `kampr`'s own terminal client send) writes placeholder cells at the cursor, then moves
the cursor as kitty does unless `C=1`. One cell model carries both kinds to every client. A cell
names one picture in one box, so each direct placement is kept as a picture of its own under an id
the node gives it: the same picture put twice at two sizes keeps both, and a source rectangle
(`x`, `y`, `w`, `h`) is cropped out when it is placed. A delete by id or of all (`d=i`, `d=a`)
blanks the placements' cells on the screen and keeps the picture to be put again; uppercase
(`d=I`, `d=A`) frees it too. Rows already in the history keep their cells, as history is sent
once. Two differences from kitty remain: text printed over a picture replaces it rather than
drawing on it, so `z` means nothing; and the other delete targets (by placement, cell, column,
row, number or `z`) are ignored, as a placeholder cell has no record of them.

**A reflowed view stacks pictures.** A narrow viewer of a primary-screen session (docs/04, "A
reflowed view") gets pictures a program printed side by side one under another, each whole, with
the text between its left edge and the next one's (a caption under each) going with it, rather
than wrapping their rows into each other. A picture wider than the view on its own is shown under
an id of the view's own, the view's width across with its shape kept: its box is a `<id>.cells`
and a `<id>.from` naming the picture, so it goes when that one is freed. Claude Code is never
reflowed (its fullscreen is the alternate screen, and a harness's view is its own), and it stacks
its pictures itself.

**`kampr attach`** passes the program's bytes to its terminal, and the graphics query is one of
the questions that terminal answers for itself, so Ghostty under `kampr attach` draws the picture
itself. A session on a herdr desk is answered by herdr, which cannot draw, so it gets no pictures.
herdr panes are herdr's terminal and are unchanged.

## The wire

Nothing new on the socket. A placeholder cell is an ordinary cell: `x` is `U+10EEEE`, `m` holds
the diacritics, and the style's `fg` is the image id. A client fetches the picture through the
attachment route with a new id form:

```
GET /api/attachment/<node>/<local>/<id>      id = base64url("img" ␟ <image id in decimal>)
200  Content-Type: image/png
     X-Kampr-Cells: 17x8                      the placement's box, columns x rows
404  the image was freed, or this pane never had it
```

It carries the record gate, so a read-only device can look.

A tap asks for `imgsrc␟<image id>` instead: the picture the thumbnail was drawn from, when it came
in through Kampr's paste and this node still keeps it. The node finds it among its newest 64
pastes by shape (within 3%) and by what it holds (shrunk to the thumbnail's size, a mean
difference of at most 12 in 255; Claude's own thumbnail of a paste measured 0.8), and serves the
paste's own file. Anything else, a picture that never came that way or a paste since swept,
is served the thumbnail. A peer's pane is fetched over the mesh
like any attachment, with `cells` on `att.open`. A hub older than this answers `404`.

## Reading a placeholder cell

Kitty's rules, in `kampr_core::placeholder` and `dev.kampr.terminal.render.Placeholders`:

- The base is `U+10EEEE`. The image id is the foreground: 24-bit RGB as `r<<16|g<<8|b`, or an
  indexed colour's index. A third diacritic is the id's top byte.
- The first diacritic is the row and the second the column, each an index into kitty's table of
  297 combining marks. A missing column is the cell to the left's plus one, when that cell has the
  same id and row; a missing row is that cell's row.
- The picture is scaled to fit the box (`X-Kampr-Cells`) keeping its aspect ratio, and centred.
  The cell at (row, column) shows the part of it under that cell.

A client that has no picture for an id yet draws the cell blank, never the private-use glyph.

## Clients

- **Web, phone, desktop.** `GridRenderer` draws the slice of the picture in place of each
  placeholder run, from a per-pane cache filled by `AttachmentApi`. A `404` is not asked again
  until the pane's next `grid.reset`. A tap or click on a drawn picture opens what it was drawn from where a
  conversation's pictures open, the files route with its own way back, zoom and download,
  read-only devices included, and is never also sent to
  the program as a click: Claude Code takes clicks, and one press acting twice would act once on a
  machine nobody is looking at. An empty box (no picture yet, or a `404`) is tapped as any cell is.
- **`kampr` (the terminal client)** draws only what its own terminal can draw. On a terminal that
  answers kitty's graphics query it sends the picture once, under an id of its own, with `U=1`, and
  lets the placeholder cells through with that id as their colour; a `grid.reset` repaints the cells
  and sends nothing again. On sixel or iTerm2 it draws each visible
  box with the inline renderer it uses for conversation pictures. On anything else the cells are blank.
