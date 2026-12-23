use super::Pass;
use forma_projection::{PaintKind, PaintSpan, Primitive, Projection};

impl Pass<'_, '_, '_> {
    pub(super) fn finish_span(
        &mut self,
        node: usize,
        kind: PaintKind,
        anchor: forma_model::Anchor,
    ) {
        let result = &mut self.result;
        let previous = result.spans.last();
        let items = previous.map_or(0, |span| span.items.end)..result.display_list.len();
        let preload = previous.map_or(0, |span| span.preload.end)..result.preload.len();
        if anchor != forma_model::Anchor::Center {
            for item in result.display_list[items.clone()]
                .iter_mut()
                .chain(&mut result.preload[preload.clone()])
            {
                item.options.anchor = anchor;
            }
        }
        if !items.is_empty() || !preload.is_empty() || matches!(kind, PaintKind::Editable(_)) {
            result.spans.push(PaintSpan {
                states: None,
                node,
                kind,
                items,
                preload,
            });
        }
    }
}

pub(super) fn sort(projection: &mut Projection, starts: &[usize]) {
    let boxes = &projection.layout.boxes;
    if projection.layers.is_empty() {
        projection.spans = Vec::new();
        projection
            .display_list
            .sort_by_key(|item| boxes[item.node].layer);
        projection
            .sources
            .sort_by_key(|item| boxes[item.node].layer);
        projection.modals.sort_by_key(|item| boxes[item.node].layer);
        return;
    }
    let mut paths = vec![Vec::new(); boxes.len()];
    for layer in &projection.layers {
        if let Some(parent) = layer.parent {
            paths[layer.node] = paths[projection.layers[parent].node].clone();
        }
        if layer.style.is_some() {
            paths[layer.node].push((boxes[layer.node].layer, starts[layer.node], layer.node));
        }
    }
    let order = |node: usize, position| {
        paths[node]
            .iter()
            .copied()
            .chain(std::iter::once((boxes[node].layer, position, node)))
    };
    let hit_order = |node: usize| order(node, starts[node]);
    projection
        .sources
        .sort_by(|left, right| hit_order(left.node).cmp(hit_order(right.node)));
    projection
        .modals
        .sort_by(|left, right| hit_order(left.node).cmp(hit_order(right.node)));
    if !projection.scroll_regions.is_empty() {
        let layers = &projection.layers;
        let regions = &mut projection.scroll_regions;
        regions
            .sort_by(|a, b| hit_order(layers[a.layer].node).cmp(hit_order(layers[b.layer].node)));
        let mut parents = vec![None; layers.len()];
        for (id, region) in regions.iter_mut().enumerate() {
            parents[region.layer] = Some(id);
            region.foreground = projection
                .sources
                .partition_point(|s| hit_order(s.node).lt(hit_order(layers[region.layer].node)));
        }
        for (layer, node) in layers.iter().enumerate() {
            let parent = node.parent.and_then(|p| parents[p]);
            if let Some(id) = parents[layer] {
                regions[id].parent = parent.filter(|p| regions[*p].modal == regions[id].modal);
            } else {
                parents[layer] = parent;
            }
        }
    }
    let mut spans: Vec<_> = std::mem::take(&mut projection.spans)
        .into_iter()
        .enumerate()
        .collect();
    spans.sort_unstable_by(|(first, left), (second, right)| {
        order(left.node, *first).cmp(order(right.node, *second))
    });
    let reordered = spans
        .iter()
        .enumerate()
        .any(|(index, (old, _))| index != *old);
    projection.spans = spans.into_iter().map(|(_, span)| span).collect();
    if reordered {
        reorder(
            &mut projection.display_list,
            &mut projection.spans,
            |span| &mut span.items,
        );
        reorder(&mut projection.preload, &mut projection.spans, |span| {
            &mut span.preload
        });
    }
}

fn reorder(
    items: &mut [Primitive],
    spans: &mut [PaintSpan],
    range: fn(&mut PaintSpan) -> &mut std::ops::Range<usize>,
) {
    let mut destinations = vec![0; items.len()];
    let mut cursor = 0;
    for span in spans {
        let source = range(span);
        let end = cursor + source.len();
        for (destination, index) in destinations[source.clone()].iter_mut().zip(cursor..end) {
            *destination = index;
        }
        *source = cursor..end;
        cursor = end;
    }
    for index in 0..items.len() {
        while destinations[index] != index {
            let target = destinations[index];
            items.swap(index, target);
            destinations.swap(index, target);
        }
    }
}
