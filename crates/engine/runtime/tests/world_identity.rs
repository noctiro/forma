//! A logical panel owns its viewport across visibility and parent changes.
#[cfg(test)]
mod tests {
    use forma_model::{Theme, View};
    use forma_runtime::{
        ConnectionId, PlayerId, Program, Viewer,
        world::{self, Shape, WorldMount},
    };
    use std::{sync::Arc, time::Duration};
    fn viewer() -> Viewer {
        Viewer {
            player: PlayerId(1),
            connection: ConnectionId(1),
        }
    }
    fn ns(m: &WorldMount<()>) -> String {
        let (_, i) = m.presentation(viewer()).unwrap();
        i.nodes()
            .find_map(|(_, _, n)| n.panel_namespace().map(|n| n.as_str().to_owned()))
            .unwrap()
    }
    fn panel() -> world::WorldView<'static, ()> {
        world::panel(View::from("panel")).identity("pane")
    }
    fn ids(m: &WorldMount<()>) -> Vec<world::SpatialId> {
        m.presentation(viewer())
            .unwrap()
            .1
            .nodes()
            .map(|(id, _, _)| id)
            .collect()
    }
    #[test]
    fn panel_identity_root_to_child() {
        let mut m = WorldMount::default();
        m.grant(viewer());
        m.update(1, &[viewer()], &Theme::dark(), Duration::ZERO, || {
            Ok(panel())
        })
        .unwrap();
        let origin = ns(&m);
        let old = ids(&m);
        m.update(2, &[viewer()], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group([panel()]))
        })
        .unwrap();
        assert_eq!(ids(&m)[1], old[0]);
        assert_eq!(
            origin,
            ns(&m),
            "same spatial identity should keep its panel namespace"
        );
    }
    #[test]
    fn removed_panel_while_hidden() {
        let mut m = WorldMount::default();
        m.grant(viewer());
        m.update(1, &[viewer()], &Theme::dark(), Duration::ZERO, || {
            Ok(panel())
        })
        .unwrap();
        let origin = ns(&m);
        m.update(2, &[], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group([]))
        })
        .unwrap();
        m.update(3, &[viewer()], &Theme::dark(), Duration::ZERO, || {
            Ok(panel())
        })
        .unwrap();
        assert_ne!(
            origin,
            ns(&m),
            "deleted and recreated node must not restore viewport history"
        );
    }
    fn test_scroll(hidden: bool, deleted: bool) {
        use forma_model::{ScrollAxis, ScrollPosition};
        use forma_runtime::Session;
        use std::sync::Mutex;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let p = Program::new(
            || 0u32,
            |v, (), _| {
                v.set(*v.read() + 1);
            },
        )
        .world("w", move |v| {
            let capture = Arc::clone(&record);
            let list = View::compose(move |ctx| {
                capture
                    .lock()
                    .unwrap()
                    .push((ctx.id.clone(), ctx.scroll_position().map(|p| p.offset[1])));
                Ok(ctx.node().size(120, 80).scrollable(ScrollAxis::Vertical))
            })
            .key("rows");
            let panel = world::panel(list).identity("stable");
            if deleted && *v == 1 {
                world::group([])
            } else if !deleted && *v == 1 {
                world::group([panel])
            } else {
                panel
            }
        });
        let mut store = p.store();
        let mut session = Session::default();
        let mut m = WorldMount::default();
        m.grant(viewer());
        let mut present = |store: &forma_runtime::Store<u32>, s: &Session, show: bool| {
            let obs = [world::Observer {
                viewer: viewer(),
                locale: None,
                accessibility: Default::default(),
                session: s,
            }];
            m.present(&p, "w", store, &obs[..usize::from(show)], Duration::ZERO)
                .unwrap();
        };
        present(&store, &session, true);
        let key = seen.lock().unwrap()[0].0.clone();
        session.set_position(key, ScrollPosition::new([0, 60]));
        present(&store, &session, true);
        let _ = store.update(&p, ()).unwrap();
        present(&store, &session, !hidden);
        if deleted {
            let _ = store.update(&p, ()).unwrap();
            present(&store, &session, true);
        }
        let log = seen.lock().unwrap().clone();
        assert_eq!(log[1].1, Some(60));
        assert_eq!(
            log.last().unwrap().1,
            if deleted { None } else { Some(60) },
            "history {log:?}"
        );
    }
    #[test]
    fn hidden_deleted_scroll() {
        test_scroll(true, true);
    }
    #[test]
    fn visible_deleted_scroll_control() {
        test_scroll(false, true);
    }
    #[test]
    fn panel_reparent_scroll() {
        test_scroll(false, false);
    }
    #[test]
    fn runtime_plane_region_control() {
        let mut m = WorldMount::default();
        m.grant(viewer());
        m.update(1, &[viewer()], &Theme::dark(), Duration::ZERO, || {
            Ok(world::region(Shape::Panel([1., 1.], [320, 180])).on_press(1))
        })
        .unwrap();
        let token = m.presentation(viewer()).unwrap().0;
        let ray = world::Ray::new([0., 0., 2.], [0., 0., -1.]).unwrap();
        assert_eq!(
            m.activate(viewer(), token, ray),
            Some(world::Activation::Press(1))
        );
    }
    #[test]
    fn hidden_same_panel_control() {
        let mut m = WorldMount::default();
        m.grant(viewer());
        m.update(1, &[viewer()], &Theme::dark(), Duration::ZERO, || {
            Ok(panel())
        })
        .unwrap();
        let origin = ns(&m);
        m.update(2, &[], &Theme::dark(), Duration::ZERO, || Ok(panel()))
            .unwrap();
        m.update(3, &[viewer()], &Theme::dark(), Duration::ZERO, || {
            Ok(panel())
        })
        .unwrap();
        assert_eq!(
            origin,
            ns(&m),
            "a hidden but retained node should keep its viewport history"
        );
    }

    #[test]
    fn custom_layout_sees_resolved_panel_and_model_extents() {
        let mut mount = WorldMount::<()>::default();
        mount.grant(viewer());
        mount
            .update(1, &[viewer()], &Theme::dark(), Duration::ZERO, || {
                let view = || View::compose(|ctx| Ok(ctx.node().size(90, 48)));
                Ok(world::group([
                    world::panel_with(
                        view(),
                        world::PanelOptions::new()
                            .resolution([180, 90])
                            .width(2.)
                            .fit_height(16, 80),
                    ),
                    world::panel_with(
                        view(),
                        world::PanelOptions::new()
                            .resolution([180, 90])
                            .width(2.)
                            .fit_width(20, 100),
                    ),
                    world::item("item").model_size([3., 2., 1.]),
                ])
                .custom_layout(|measures, frames| {
                    assert_eq!(measures[0].size, [2., 48. / 90., 0.]);
                    assert_eq!(measures[1].size, [1., 1., 0.]);
                    assert_eq!(measures[2].size, [3., 2., 1.]);
                    frames[2] =
                        world::Transform3::new([measures[1].size[0], 0., 0.], [0.; 3], 1., [0.; 3])
                            .unwrap();
                    Ok(())
                }))
            })
            .unwrap();
        let (_, i) = mount.presentation(viewer()).unwrap();
        assert_eq!(i.nodes().last().unwrap().1.position(), [1., 0., 0.]);
    }
    #[test]
    fn custom_hits_are_local_bounded_and_finite() {
        let pose = world::Transform3::new([0., 0., 1.], [0.; 3], 2., [0.; 3]).unwrap();
        let ray = world::Ray::new([0., 0., 5.], [0., 0., -1.]).unwrap();
        let hit = |distance| world::LocalHit {
            distance,
            normal: [0., 0., 1.],
        };
        let valid = ray
            .cast_custom(pose, [1.; 3], &|ray| Some(hit(ray.origin()[2])))
            .unwrap();
        assert_eq!(valid.distance, 4.);
        assert_eq!(valid.world_position, [0., 0., 1.]);
        for d in [0., 8., f64::NAN, -1.] {
            assert!(ray.cast_custom(pose, [1.; 3], &|_| Some(hit(d))).is_none());
        }
    }
    #[test]
    fn path_and_scale_sample_the_same_clock() {
        let clip = world::parallel([
            world::follow_path([[1., 0., 0.], [1., 1., 0.]]),
            world::scale_by(4.),
        ]);
        let pose = clip.sample(clip.duration()).unwrap();
        assert_eq!(pose.position(), [1., 1., 0.]);
        assert_eq!(pose.scale(), 4.);
        assert!(world::scale_by(-1.).sample(Duration::ZERO).is_err());
        assert!(
            world::follow_path([[f64::NAN; 3], [0.; 3]])
                .sample(Duration::from_secs(1))
                .is_err()
        );
    }
}
