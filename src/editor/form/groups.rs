use super::{Choice, Value};
use crate::{model::Settings, style::*, tree::node_icon};
use gpui::{Div, FontWeight, div, prelude::*, px, rgba};

const STEP: f32 = 22.;
const MAX_DEPTH: usize = 12;

pub(super) struct Branch {
    parent: bool,
    continued: [bool; MAX_DEPTH],
}

// 倒序查看每一列下方是否还有同级节点。遇到父节点时，结束其子树的竖线。
pub(super) fn branches(
    depths: impl ExactSizeIterator<Item = usize> + DoubleEndedIterator,
) -> Vec<Branch> {
    let mut result = Vec::with_capacity(depths.len());
    let mut pending = [false; MAX_DEPTH];
    let mut next = 0;
    for depth in depths.rev() {
        let level = depth.min(MAX_DEPTH);
        pending[level..].fill(false);
        result.push(Branch {
            parent: next > depth,
            continued: pending,
        });
        if level > 0 {
            pending[level - 1] = true;
        }
        next = depth;
    }
    result.reverse();
    result
}

pub(super) fn label(
    prefs: &Settings,
    choice: &Choice,
    branch: &Branch,
    checked: bool,
    p: Theme,
) -> Div {
    let Value::Parent(id) = choice.value else {
        unreachable!()
    };
    let folder = id.and_then(|id| prefs.folder(id));
    let depth = choice.depth.min(MAX_DEPTH);
    let color = rgba((p.muted << 8) | 0x99);
    let mut label = row()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(28.))
        .gap(px(6.))
        .pl(px(STEP * depth as f32));
    for column in 0..depth {
        let x = STEP * column as f32 + 11.;
        let last_column = column + 1 == depth;
        let continues = branch.continued[column];
        if continues {
            label = label.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(-2.))
                    .w(px(1.))
                    .h(px(30.))
                    .bg(color),
            );
        }
        if last_column {
            label = label.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(-2.))
                    .w(px(10.))
                    .h(px(16.))
                    .border_color(color)
                    .border_b_1()
                    .when(!continues, |line| line.border_l_1().rounded_bl_sm()),
            );
        }
    }
    if branch.parent && depth < MAX_DEPTH {
        label = label.child(
            div()
                .absolute()
                .left(px(STEP * depth as f32 + 11.))
                .bottom_0()
                .w(px(1.))
                .h(px(5.))
                .bg(color),
        );
    }
    label
        .child(
            row()
                .size(px(STEP))
                .flex_none()
                .justify_center()
                .child(node_icon(
                    true,
                    folder.and_then(|f| f.color),
                    folder.and_then(|f| f.icon.as_deref()),
                    None,
                    p,
                )),
        )
        .child(
            text(&choice.label, 12., if checked { p.accent } else { p.text })
                .font_weight(if branch.parent {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .min_w_0()
                .flex_1()
                .truncate(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_siblings_keep_ancestor_lines_until_the_last_child() {
        let rows = branches([0, 1, 2, 2, 1, 0, 1].into_iter());
        assert!(rows[0].parent && rows[1].parent && rows[5].parent);
        assert_eq!(rows[1].continued[..1], [true]);
        assert_eq!(rows[2].continued[..2], [true, true]);
        assert_eq!(rows[3].continued[..2], [true, false]);
        assert!(!rows[4].continued[0]);
        assert!(!rows[6].continued[0]);
    }
}
