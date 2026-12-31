use super::{FileDiff, Kind, Line, intra};

/// Past this a line is not read across but searched for what changed in it: a JSON file on one line.
const LONGEST: usize = 4_000;
const AROUND: usize = 200;

/// Lines too long to draw, as what changed in each and a little either side. For reading only: a
/// patch rebuilt from these would not apply.
pub fn focus(file: &mut FileDiff) {
    for hunk in &mut file.hunks {
        let mut at = 0;
        while at < hunk.lines.len() {
            let gone = intra::run(&hunk.lines, at, Kind::Removed);
            let came = intra::run(&hunk.lines, at + gone, Kind::Added);
            let (was, is) = hunk.lines[at..].split_at_mut(gone);
            for (was, is) in was.iter_mut().zip(is.iter_mut().take(came)) {
                pair(was, is);
            }
            at += (gone + came).max(1);
        }
        for line in hunk.lines.iter_mut().filter(|l| l.text.len() > LONGEST + 100) {
            let end = line.text.len();
            window(line, 0, end);
        }
    }
}

fn pair(was: &mut Line, is: &mut Line) {
    let (a, b) = (&was.text, &is.text);
    if a.len().max(b.len()) <= LONGEST {
        return;
    }
    let shorter = a.len().min(b.len());
    let head = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let ends = a.bytes().rev().zip(b.bytes().rev());
    let tail = ends.take(shorter - head).take_while(|(x, y)| x == y).count();
    let (from, kept) = (head.saturating_sub(AROUND), tail.saturating_sub(AROUND));
    let ends = (a.len() - kept, b.len() - kept);
    window(was, from, ends.0);
    window(is, from, ends.1);
    (was.marks, is.marks) = intra::changed(&was.text, &is.text);
}

fn window(line: &mut Line, from: usize, to: usize) {
    let text = &line.text;
    let from = text.floor_char_boundary(from);
    let to = text.floor_char_boundary(to.min(from + LONGEST));
    let before = if from > 0 { "… " } else { "" };
    let after = match text.len() - to {
        0 => String::new(),
        left => format!(" … {left} more bytes"),
    };
    line.text = format!("{before}{}{after}", &text[from..to]);
    line.marks.clear();
}

#[cfg(test)]
mod tests {
    use crate::diff::{focus, parse};

    #[test]
    fn a_line_too_long_to_read_is_shown_where_it_changed() {
        let (head, tail) = ("é".repeat(5_000), "z".repeat(9_000));
        let patch = format!("@@ -1 +1 @@\n-{head} old {tail}\n+{head} new {tail}\n");
        let mut file = parse(&patch).remove(0);
        focus(&mut file);
        for (line, said) in file.hunks[0].lines.iter().zip(["old", "new"]) {
            assert!(line.text.len() < 600, "{}", line.text.len());
            assert!(line.text.starts_with("… é") && line.text.ends_with(" more bytes"));
            let marked: Vec<&str> = line.marks.iter().map(|m| &line.text[m.clone()]).collect();
            assert_eq!(marked, [said]);
        }
    }

    #[test]
    fn a_long_line_with_nothing_beside_it_is_shown_from_its_beginning() {
        let mut file = parse(&format!("@@ -0,0 +1 @@\n+{}\n", "w".repeat(10_000))).remove(0);
        focus(&mut file);
        assert!(file.hunks[0].lines[0].text.ends_with("w … 6000 more bytes"));
    }
}
