//! Exercise resource coverage without a host or browser runtime.
use forma_discovery::{Coverage, Sample, Scenario, discover};
use forma_model::{EngineError, Node, NodeId, ScrollAxis, ScrollExtent};

#[derive(Clone)]
struct Document(u64);

impl Scenario for Document {
    type Action = ();
    fn resolve(&self) -> Result<Sample<()>, EngineError> {
        let mut node = Node::new("rows")
            .size(40, 10)
            .scrollable(ScrollAxis::Vertical);
        node.scroll_mut().extent = Some(ScrollExtent {
            offset: [0, self.0],
            maximum: [0, 35],
        });
        Ok(Sample::Canvas(node.into()))
    }
    fn scroll(&mut self, key: NodeId, offset: u64) {
        assert_eq!(key.as_str(), "rows");
        self.0 = offset;
    }
}

#[test]
fn coverage_preserves_the_initial_window_and_visits_the_partial_tail() {
    let document = Document(10);
    for (coverage, expected) in [
        (Coverage::Quick, vec![10, 0, 17, 35]),
        (Coverage::Full, vec![10, 0, 20, 30, 35]),
    ] {
        let key = NodeId::from_path("rows");
        let mut missing = vec![&key];
        let mut offsets = Vec::new();
        discover(&document, coverage, &mut missing, &mut |sample| {
            if let Sample::Canvas(view) = sample {
                offsets.push(view.tree().scroll.as_ref().unwrap().extent.unwrap().offset[1]);
            }
            Ok(())
        })
        .unwrap();
        assert!(missing.is_empty());
        assert_eq!(offsets, expected);
        assert_eq!(document.0, 10);
    }
}
