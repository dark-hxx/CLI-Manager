use super::*;
use Edge::*;

fn split(d: &mut Desktop, new: u64, next_to: u64, at: Edge) {
    let target = d.leaf(next_to).unwrap().id;
    d.add(new, true);
    assert!(d.place(new, target, Some(at), None));
}
fn grid() -> Desktop {
    let mut d = Desktop::default();
    d.add(1, true);
    split(&mut d, 2, 1, Right);
    split(&mut d, 3, 1, Bottom);
    split(&mut d, 4, 2, Bottom);
    d
}
fn verify(d: &Desktop, ids: &[u64]) {
    let mut all = d.tabs();
    all.sort_unstable();
    assert_eq!(all, ids);
    let mut seen = HashSet::new();
    for group in &d.groups {
        assert!(group.visible(group.focus.unwrap()));
        assert!(seen.insert(group.id));
        for l in group.leaves() {
            assert!(seen.insert(l.id));
            assert!(l.tabs.contains(&l.active));
        }
    }
}
#[test]
fn four_directions_and_invalid_drops_preserve_the_handles() {
    for edge in [Left, Right, Top, Bottom] {
        let mut d = Desktop::default();
        d.add(1, true);
        let pane = d.leaf(1).unwrap().id;
        assert!(!d.place(1, pane, Some(edge), None));
        split(&mut d, 2, 1, edge);
        let PaneNode::Split(s) = &d.current().unwrap().root else {
            panic!()
        };
        assert_eq!(s.vertical, edge.vertical());
        assert_eq!(s.first.first().active, if edge.first() { 2 } else { 1 });
        assert_eq!(d.leaf(1).unwrap().id, pane);
        let before = d.clone();
        assert!(!d.place(1, 999, None, None));
        assert!(!d.place(1, pane, None, Some(2)));
        assert!(!d.place(999, pane, Some(edge), None));
        assert!(!d.merge_group(d.selected.unwrap(), pane, edge));
        assert_eq!(d, before);
    }
}

#[test]
fn independent_split_ratios_and_geometric_neighbors() {
    let mut d = grid();
    for (tab, direction, dest) in [
        (1, Left, None),
        (1, Bottom, Some(3)),
        (3, Right, Some(4)),
        (4, Left, Some(3)),
        (4, Top, Some(2)),
        (2, Right, None),
    ] {
        d.activate(tab);
        assert_eq!(d.current().unwrap().neighbor(direction), dest);
    }
    let PaneNode::Split(s) = &d.current().unwrap().root else {
        panic!()
    };
    let (root, a, b) = (s.id, s.first.id(), s.second.id());
    d.percent(a, 10);
    d.percent(b, 99);
    d.percent(root, 41);
    let PaneNode::Split(s) = &d.current().unwrap().root else {
        panic!()
    };
    assert_eq!(s.percent, 41);
    assert!(matches!(&s.first,PaneNode::Split(n) if n.percent==20));
    assert!(matches!(&s.second,PaneNode::Split(n) if n.percent==80));
    split(&mut d, 5, 2, Top);
    split(&mut d, 6, 4, Right);
    assert_eq!(d.current().unwrap().leaves().len(), 6);
    d.merge_leaf(1);
    assert_eq!(d.current().unwrap().leaves().len(), 5);
    assert_eq!(d.leaf(3).unwrap().tabs, [3, 1]);
    d.swap(5);
    verify(&d, &[1, 2, 3, 4, 5, 6]);
    d.remove(6);
    verify(&d, &[1, 2, 3, 4, 5]);
}

#[test]
fn reordering_moving_and_reopening_never_reassigns_a_sibling() {
    let mut d = grid();
    let pane = d.leaf(1).unwrap().id;
    assert!(d.place(3, pane, None, Some(1)));
    assert!(d.place(2, pane, None, None));
    assert!(d.place(2, pane, None, Some(3)));
    assert_eq!(d.leaf(2).unwrap().tabs, [2, 3, 1]);
    d.move_to_end(3);
    d.replace(2, 8);
    assert_eq!(d.focus(), Some(8));
    assert_eq!(d.leaf(8).unwrap().tabs, [8, 1, 3]);
    d.replace(8, 4);
    d.remove(8);
    assert_eq!(d.focus(), Some(1));
    assert!(d.place(3, pane, Some(Left), None));
    assert_eq!(d.current().unwrap().leaves().len(), 3);
    verify(&d, &[1, 3, 4]);
    d.remove(3);
    d.remove(1);
    assert!(!d.current().unwrap().split());
    assert_eq!(d.focus(), Some(4));
    d.remove(4);
    assert!(d.current().is_none());
}

#[test]
fn workspans_preserve_focus_through_changes_and_whole_tree_drops() {
    let mut d = grid();
    let a = d.selected.unwrap();
    d.add(5, true);
    split(&mut d, 6, 5, Bottom);
    let b = d.selected.unwrap();
    d.add(7, true);
    let c = d.selected.unwrap();
    for _ in 0..3 {
        for (id, focus, n) in [(a, 4, 4), (b, 6, 2), (c, 7, 1)] {
            d.selected = Some(id);
            assert_eq!(d.focus(), Some(focus));
            assert_eq!(d.current().unwrap().leaves().len(), n);
        }
    }
    d.reorder(a, b, true);
    assert_eq!(d.groups[1].id, a);
    d.reorder(c, b, false);
    assert_eq!(d.groups[0].id, c);
    assert!(d.merge_group(b, d.leaf(2).unwrap().id, Left));
    assert_eq!(d.current().unwrap().leaves().len(), 6);
    d.detach(1, Some(c));
    assert_eq!(d.groups[0].tabs(), [1]);
    d.separate(5);
    assert_eq!(d.groups.len(), 7);
    assert_eq!(d.focus(), Some(5));
    d.ensure_tabs(&[1, 2, 3, 4, 5, 6, 7], false);
    verify(&d, &[1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(d.groups.len(), 1);
    assert_eq!(d.focus(), Some(5));
}

#[test]
fn partial_restore_keeps_ratios_and_names_without_resurrecting_duplicates() {
    let mut d = grid();
    d.percent(d.current().unwrap().root.id(), 65);
    d.groups[0].name = "交叉项目".into();
    d.groups.push(d.groups[0].clone());
    let raw = serde_json::to_string(&d).unwrap();
    let mut restored = serde_json::from_str::<Desktop>(&raw)
        .unwrap()
        .remap(&HashMap::from([(1, 9), (3, 10), (4, 11)]));
    assert_eq!(restored.focus(), Some(11));
    assert!(matches!(&restored.current().unwrap().root,PaneNode::Split(s) if s.percent==65));
    assert_eq!(restored.groups.len(), 1);
    assert_eq!(restored.current().unwrap().name, "交叉项目");
    split(&mut restored, 12, 11, Top);
    verify(&restored, &[9, 10, 11, 12]);
}
