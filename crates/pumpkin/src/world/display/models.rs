//! Native models are shared by eligible logins and never registered with a chunk.
use super::*;
use forma_runtime::world::{BlockSpec, ItemDisplay, ItemSpec, Transform3};

#[derive(Clone, PartialEq)]
pub(crate) enum DisplayModel {
    Item(Transform3, ItemSpec, [f64; 3]),
    Block(Transform3, BlockSpec, [f64; 3]),
}
use pumpkin::entity::decoration::display::{BlockDisplayEntity, DisplayEntity, ItemDisplayEntity};
use pumpkin_data::{Block, data_component_impl::ItemModelImpl, item::Item, item_stack::ItemStack};

impl DisplayModel {
    pub(crate) fn local(&self) -> Transform3 {
        match self {
            Self::Item(t, ..) | Self::Block(t, ..) => *t,
        }
    }

    fn size(&self) -> [f64; 3] {
        match self {
            Self::Item(_, _, s) | Self::Block(_, _, s) => *s,
        }
    }
    pub(crate) fn same_resource(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Item(_, a, s), Self::Item(_, b, t)) => a == b && s == t,
            (Self::Block(_, a, s), Self::Block(_, b, t)) => a == b && s == t,
            _ => false,
        }
    }
}

pub(crate) struct Model {
    local: Transform3,
    size: [f64; 3],
    kind: Kind,
}
enum Kind {
    Item(Box<ItemStack>, u8),
    Block(i32),
}
fn mode(display: ItemDisplay) -> u8 {
    match display {
        ItemDisplay::None => 0,
        ItemDisplay::ThirdPersonLeft => 1,
        ItemDisplay::ThirdPersonRight => 2,
        ItemDisplay::FirstPersonLeft => 3,
        ItemDisplay::FirstPersonRight => 4,
        ItemDisplay::Head => 5,
        ItemDisplay::Gui => 6,
        ItemDisplay::Ground => 7,
        ItemDisplay::Fixed => 8,
    }
}
impl Model {
    pub(crate) fn resolve(model: &DisplayModel) -> Result<Self, Error> {
        let (local, kind) = match model {
            DisplayModel::Item(p, spec, _) => {
                let item =
                    Item::from_registry_key(spec.id.strip_prefix("minecraft:").unwrap_or(&spec.id))
                        .ok_or(Error::InvalidInput("unknown display item"))?;
                let mut stack = ItemStack::new(1, item);
                if let Some(id) = &spec.model {
                    stack.set_data_component(ItemModelImpl {
                        id: id.clone().into(),
                    });
                }
                (*p, Kind::Item(Box::new(stack), mode(spec.display)))
            }
            DisplayModel::Block(p, spec, _) => {
                let block = Block::from_registry_key(
                    spec.id.strip_prefix("minecraft:").unwrap_or(&spec.id),
                )
                .ok_or(Error::InvalidInput("unknown display block"))?;
                let mut state = block.default_state.id;
                for (key, value) in &spec.states {
                    let prop = block
                        .parse_property(key, value)
                        .map_err(|_| Error::InvalidInput("invalid block property"))?;
                    state = block
                        .with_property(state, prop)
                        .ok_or(Error::InvalidInput("invalid block state"))?;
                }
                (*p, Kind::Block(i32::from(state.as_u16())))
            }
        };
        Ok(Self {
            local,
            kind,
            size: model.size(),
        })
    }
    pub(crate) fn spawn(
        &self,
        ids: &EntityIds,
        world: &Arc<World>,
        options: &Options,
    ) -> Result<Native, Error> {
        let (display, tracked) = match &self.kind {
            Kind::Item(stack, mode) => {
                let obj = ItemDisplayEntity::new(entity(
                    ids,
                    world,
                    options.position,
                    &EntityType::ITEM_DISPLAY,
                )?);
                obj.set_item((**stack).clone());
                obj.set_item_display_mode(*mode);
                (Object::Item(Arc::clone(&obj)), Tracked::new(obj))
            }
            Kind::Block(id) => {
                let obj = BlockDisplayEntity::new(entity(
                    ids,
                    world,
                    options.position,
                    &EntityType::BLOCK_DISPLAY,
                )?);
                obj.set_block_state(*id);
                (Object::Block(Arc::clone(&obj)), Tracked::new(obj))
            }
        };
        let object = Native {
            display,
            tracked,
            size: self.size,
        };
        object.configure(options, self.local)?;
        Ok(object)
    }
}
enum Object {
    Item(Arc<ItemDisplayEntity>),
    Block(Arc<BlockDisplayEntity>),
}
pub(crate) struct Native {
    size: [f64; 3],
    display: Object,
    tracked: Tracked,
}
impl Native {
    pub(crate) fn unpair(&mut self, user: uuid::Uuid) {
        if let Some(player) = self
            .tracked
            .1
            .remove(&user)
            .and_then(|owner| owner.upgrade())
        {
            self.tracked.0.remove_player(&player);
        }
    }

    pub(crate) fn pair(&mut self, player: &Arc<Player>) {
        self.tracked.pair(player, true);
    }
    pub(crate) fn configure(&self, options: &Options, local: Transform3) -> Result<(), Error> {
        if local.position().iter().any(|v| v.abs() > 30_000_000.)
            || !(0.000001..=4096.).contains(&local.scale())
        {
            return Err(Error::InvalidInput("native display transform out of range"));
        }
        let display: &DisplayEntity = match &self.display {
            Object::Item(o) => &o.display,
            Object::Block(o) => &o.display,
        };
        let pose = Transform3::new(
            [0.; 3],
            [
                options.yaw.into(),
                options.pitch.into(),
                options.roll.into(),
            ],
            options.width,
            [0.; 3],
        )
        .and_then(|t| t.compose(local))
        .map_err(|_| Error::InvalidInput("invalid model pose"))?;
        let corner = if matches!(self.display, Object::Block(_)) {
            self.size.map(|v| v * (-0.5))
        } else {
            [0.; 3]
        };
        let [x, y, z] = pose
            .transform_point(corner)
            .map_err(|_| Error::InvalidInput("invalid model offset"))?;
        let moved = display.entity.pos.load() != options.position;
        if moved {
            display.entity.set_pos(options.position);
        }
        let [sx, sy, sz] = self.size.map(|n| (n * pose.scale()) as f32);
        if [sx, sy, sz].iter().any(|n| !(0.000001..=4096.).contains(n)) {
            return Err(Error::InvalidInput("invalid display size"));
        }
        display.set_scale(Vector3::new(sx, sy, sz));
        display.set_translation(Vector3::new(x as f32, y as f32, z as f32));
        display.set_left_rotation(pose.quaternion().map(|v| v as f32));
        display.set_brightness(FULL_BRIGHT);
        display.set_view_range((options.distance / 64.) as f32);
        display.set_teleport_duration(options.interpolation);
        display.set_interpolation_duration(options.interpolation);
        display.set_interpolation_start_delta_ticks(0);
        self.tracked.flush(moved);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use forma_runtime::world::{BlockSpec, ItemSpec};

    #[test]
    fn registry_models_resolve_before_any_pairing() {
        let pose = Transform3::IDENTITY;
        let model = Model::resolve(&DisplayModel::Item(
            pose,
            ItemSpec::new("minecraft:paper")
                .model("shop:lamp")
                .display(ItemDisplay::Fixed),
            [1.; 3],
        ))
        .unwrap();
        let Kind::Item(stack, 8) = model.kind else {
            panic!("wrong display mode")
        };
        assert_eq!(
            stack.get_data_component::<ItemModelImpl>().unwrap().id,
            "shop:lamp"
        );
        let log = |axis| {
            DisplayModel::Block(
                pose,
                BlockSpec::new("minecraft:oak_log").state("axis", axis),
                [1.; 3],
            )
        };
        let state = |axis| {
            let Kind::Block(id) = Model::resolve(&log(axis)).unwrap().kind else {
                panic!("expected block")
            };
            id
        };
        assert_ne!(state("x"), state("z"));
        assert!(Model::resolve(&log("invalid")).is_err());
        assert!(Model::resolve(&DisplayModel::Item(pose, "unknown:item".into(), [1.; 3])).is_err());
    }
}
