//! Extrait de RT One.

use crate::model::Marks;

pub(crate) fn same_marks(a: &Marks, b: &Marks) -> bool {
    let v = |m: &Marks| [m.start, m.intro, m.refrain_in, m.refrain_out, m.outro, m.end, m.fade_in];
    v(a).iter().zip(v(b)).all(|(x, y)| (x - y).abs() < 0.002)
}
