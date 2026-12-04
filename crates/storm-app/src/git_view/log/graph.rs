use gpui_kit::*;

#[derive(Clone, Debug)]
pub(super) struct Row {
    lane: usize,
    color: usize,
    width: usize,
    edges: Vec<(usize, f32, usize, f32, usize)>,
}
pub(super) fn rows(commits: &[storm_git::Commit]) -> Vec<Row> {
    let mut lanes: Vec<(String, usize)> = vec![];
    let mut next_color = 0;
    let mut rows = vec![];
    for commit in commits {
        let existing = lanes.iter().position(|(id, _)| id == &commit.id);
        let lane = existing.unwrap_or_else(|| {
            let i = lanes.len();
            lanes.push((commit.id.clone(), next_color));
            next_color += 1;
            i
        });
        let color = lanes[lane].1;
        let before = lanes.clone();
        lanes.remove(lane);
        for (i, parent) in commit.parents.iter().enumerate() {
            if !lanes.iter().any(|(id, _)| id == parent) {
                let color = if i == 0 {
                    color
                } else {
                    let c = next_color;
                    next_color += 1;
                    c
                };
                lanes.insert((lane + i).min(lanes.len()), (parent.clone(), color));
            }
        }
        let mut edges = vec![];
        for (i, (id, c)) in before.iter().enumerate() {
            if i == lane {
                if existing.is_some() {
                    edges.push((i, 0., lane, 0.5, *c));
                }
            } else if let Some(j) = lanes.iter().position(|(p, _)| p == id) {
                edges.push((i, 0., j, 1., *c));
            }
        }
        for parent in &commit.parents {
            if let Some(j) = lanes.iter().position(|(id, _)| id == parent) {
                edges.push((lane, 0.5, j, 1., lanes[j].1));
            }
        }
        rows.push(Row {
            lane,
            color,
            width: before.len().max(lanes.len()),
            edges,
        });
    }
    let width = rows.iter().map(|r| r.width).max().unwrap_or(1);
    for row in &mut rows {
        row.width = width;
    }
    rows
}
pub(super) fn render(row: Row, filtered: bool) -> impl IntoElement {
    const COLORS: [u32; 6] = [0x79bb82, 0x68a6df, 0xc995d9, 0xd4a468, 0x65bcb7, 0xd77983];
    let lane = if filtered { 0 } else { row.lane };
    div()
        .relative()
        .h_full()
        .w(px(if filtered {
            22.
        } else {
            row.width as f32 * 12. + 12.
        }))
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    if filtered {
                        return;
                    }
                    for (from, y1, to, y2, color) in &row.edges {
                        let mut path = PathBuilder::stroke(px(1.));
                        path.move_to(
                            bounds.origin
                                + point(px(*from as f32 * 12. + 10.), bounds.size.height * *y1),
                        );
                        path.line_to(
                            bounds.origin
                                + point(px(*to as f32 * 12. + 10.), bounds.size.height * *y2),
                        );
                        if let Ok(path) = path.build() {
                            window.paint_path(path, rgb(COLORS[*color % COLORS.len()]));
                        }
                    }
                },
            )
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .left(px(lane as f32 * 12. + 6.))
                .top(px(10.))
                .size_2()
                .rounded_full()
                .bg(rgb(COLORS[row.color % COLORS.len()])),
        )
}

#[cfg(test)]
mod tests {
    use super::rows;
    use storm_git::Commit;
    #[test]
    fn merge_edges_join_the_same_ancestor() {
        let commits = [
            ("merge", vec!["left", "right"]),
            ("left", vec!["root"]),
            ("right", vec!["root"]),
            ("root", vec![]),
        ]
        .into_iter()
        .map(|(id, parents)| Commit {
            id: id.into(),
            parents: parents.into_iter().map(str::to_owned).collect(),
            author: String::new(),
            date: String::new(),
            subject: String::new(),
            decorations: String::new(),
        })
        .collect::<Vec<_>>();
        let graph = rows(&commits);
        assert_eq!(graph[0].edges.len(), 2);
        assert_eq!(graph[0].width, 2);
        assert_eq!(
            graph[2]
                .edges
                .iter()
                .filter(|(_, _, _, y, _)| *y == 1.)
                .count(),
            2
        );
        assert!(graph[3].edges.iter().all(|(_, _, _, y, _)| *y == 0.5));
    }
}
