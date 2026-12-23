//! The complete workbench input protocol. Both transports accept this exact JSON.
use crate::{PreviewApp, PreviewSession};
use forma_model::{FormValues, Shortcut};
use serde::Deserialize;

/// Surface identity shared by the live and offline player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
pub(crate) enum Presentation {
    Screen,
    Hud,
    WorldPanel,
    NativeDialog,
    NativeForm,
}

/// A highlighted world control or a visual-only region. Only controls own tooltips.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorldHover {
    /// An input target ID.
    Control(usize),
    /// Index into the frame's sparse visual hints.
    Hint(usize),
}

impl WorldHover {
    pub(crate) fn control(self) -> Option<usize> {
        match self {
            Self::Control(i) => Some(i),
            Self::Hint(_) => None,
        }
    }

    pub(crate) fn marker<A>(
        self,
        frame: &forma_render::WorldPanelFrame<A>,
    ) -> Option<forma_render::WorldMarker> {
        self.resolve(frame)?.world_marker(frame.cursor_palette)
    }

    pub(crate) fn resolve<A>(
        self,
        frame: &forma_render::WorldPanelFrame<A>,
    ) -> Option<forma_render::PointerTarget<'_>> {
        match self {
            Self::Control(i) => frame.target(i).map(forma_render::PointerTarget::Control),
            Self::Hint(i) => frame
                .cursor_regions()
                .get(i)
                .map(forma_render::PointerTarget::Hint),
        }
    }
}

#[derive(Default, Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
/// Camera-relative input for the current world publication.
pub enum RayGesture {
    /// Highlight the nearest eligible hit.
    Hover,
    /// Clear the pointer.
    Leave,
    /// Primary click.
    #[default]
    Press,
    /// Modified primary click.
    ShiftPress,
    /// Describe the geometry without activation.
    Inspect,
    /// Secondary click or pickup cancellation.
    Secondary {
        /// Whether the shift key was held.
        shift: bool,
    },
    /// Horizontal and vertical wheel deltas.
    Scroll([i32; 2]),
}

#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Request {
    Disconnect {},
    Compare {
        slot: Option<usize>,
    },
    Player {
        slot: usize,
        reconnect: bool,
    },
    Open {
        index: usize,
    },
    Dispatch {
        generation: u32,
        index: usize,
    },
    Pressed {
        generation: u32,
        index: Option<usize>,
    },
    Press {
        generation: u32,
        index: usize,
        point: [i32; 2],
        shift: bool,
    },
    Secondary {
        generation: u32,
        point: [i32; 2],
        shift: bool,
    },
    Drag {
        generation: u32,
        index: usize,
        start: [i32; 2],
        end: [i32; 2],
        phase: forma_model::DragPhase,
    },
    Hover {
        generation: u32,
        point: Option<[i32; 2]>,
        scroll: [i32; 2],
    },
    Focus {
        generation: u32,
        index: usize,
    },
    Navigate {
        generation: u32,
        key: Shortcut,
    },
    Submit {
        generation: u32,
        values: FormValues,
    },
    Cancel {
        generation: u32,
    },
    Advance {
        millis: u32,
    },
    Locale {
        tag: String,
    },
    Motion {
        reduced: bool,
    },
    Pause {
        paused: bool,
    },
    Recover {},
    WorldRay {
        generation: u32,
        origin: [f64; 3],
        direction: [f64; 3],
        #[serde(default)]
        gesture: RayGesture,
    },
    Reset {},
}

// Consecutive wheel events can have been sampled before the client painted
// the first response. Every publication breaks the chain unless that wheel
// still hits the same viewport in the same window after dispatch.
pub(crate) struct WheelChain {
    client: u64,
    first: u32,
    point: [i32; 2],
    target: String,
}

/// The originating window is checked on the worker, after dequeuing the event.
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InputRequest {
    pub client: u64,
    pub connection: u64,
    pub mount: u64,
    pub request: Request,
}

/// Distinguishes rejected input from a failure to display an already accepted update.
#[derive(Debug, thiserror::Error)]
pub enum RequestError {
    /// The client must read the current publication before sending further input.
    #[error("stale preview window or interaction")]
    Conflict,
    /// No valid update could be accepted.
    #[error("{0}")]
    Invalid(String),
    /// The action was accepted. Retry drawing without sending the action again.
    #[error("{0}")]
    Publication(String),
}

impl From<String> for RequestError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

impl Request {
    pub(crate) fn generation(&self) -> Option<u32> {
        match *self {
            Self::Dispatch { generation, .. }
            | Self::Pressed {
                generation,
                index: Some(_),
            }
            | Self::Press { generation, .. }
            | Self::Secondary { generation, .. }
            | Self::Drag {
                generation,
                phase: forma_model::DragPhase::Start,
                ..
            }
            | Self::Hover { generation, .. }
            | Self::Focus { generation, .. }
            | Self::Navigate { generation, .. }
            | Self::Submit { generation, .. }
            | Self::Cancel { generation }
            | Self::WorldRay { generation, .. } => Some(generation),
            _ => None,
        }
    }
}

impl<A: PreviewApp> PreviewSession<A> {
    /// Validate an input envelope and publish its result in the same operation.
    /// Returns the new snapshot, or `None` when no update was handled.
    ///
    /// # Errors
    ///
    /// A publication error is recoverable by drawing again. Never repeat the input.
    pub fn request(&mut self, json: &str) -> Result<Option<String>, RequestError> {
        self.apply_request(serde_json::from_str(json).map_err(|e| e.to_string())?)
    }

    pub(crate) fn apply_request(
        &mut self,
        input: InputRequest,
    ) -> Result<Option<String>, RequestError> {
        let InputRequest {
            client,
            connection,
            mount,
            mut request,
        } = input;
        let window = self.window();
        if connection != window.connection.0 || mount != window.mount.0 {
            return Err(RequestError::Conflict);
        }
        if !self.ready() && !matches!(request, Request::Reset {} | Request::Recover {}) {
            return Err(RequestError::Conflict);
        }
        let wheel = if let Request::Hover {
            generation,
            point: Some(point),
            scroll,
        } = &mut request
            && *scroll != [0, 0]
        {
            let current = u32::try_from(self.generation())
                .map_err(|_| "input generation exhausted".to_owned())?;
            let target = self.wheel_target(*point);
            let chain = self.wheel_chain.as_ref().filter(|chain| {
                chain.client == client
                    && chain.point == *point
                    && target == Some(chain.target.as_str())
                    && (chain.first..=current).contains(generation)
            });
            if *generation != current && chain.is_none() {
                return Err(RequestError::Conflict);
            }
            *generation = current;
            target.map(|target| WheelChain {
                client,
                first: chain.map_or(current, |c| c.first),
                point: *point,
                target: target.to_owned(),
            })
        } else {
            if request
                .generation()
                .is_some_and(|g| u64::from(g) != self.generation())
            {
                return Err(RequestError::Conflict);
            }
            None
        };
        let gesture = matches!(request, Request::Pressed { .. } | Request::Drag { .. });
        if gesture && self.gesture_owner.is_some_and(|owner| owner != client) {
            return Err(RequestError::Conflict);
        }
        if let Request::Drag {
            generation,
            index,
            start,
            phase,
            ..
        } = request
            && phase != forma_model::DragPhase::Start
            && !self.captured_drag(generation, index, start)
        {
            // The start may have been rejected, or a peer removed the target.
            return Err(RequestError::Conflict);
        }
        let result = self.dispatch_request(client, request);
        if let Some(chain) = wheel
            && matches!(result, Ok(Some(_)))
            && self.window() == window
            && self.wheel_target(chain.point) == Some(chain.target.as_str())
        {
            self.wheel_chain = Some(chain);
        }
        if gesture {
            self.track_gesture(client);
        }
        result.map_err(|e| {
            if self.ready() {
                RequestError::Invalid(e)
            } else {
                RequestError::Publication(e)
            }
        })
    }

    fn dispatch_request(
        &mut self,
        client: u64,
        request: Request,
    ) -> Result<Option<String>, String> {
        if self.is_world()
            && matches!(
                request,
                Request::Dispatch { .. }
                    | Request::Pressed { .. }
                    | Request::Press { .. }
                    | Request::Secondary { .. }
                    | Request::Drag { .. }
                    | Request::Hover { .. }
                    | Request::Focus { .. }
                    | Request::Navigate { .. }
            )
        {
            return Err("world input requires a ray".into());
        }
        match request {
            Request::Compare { slot } => self.compare(slot)?,
            Request::Disconnect {} => self.disconnect(self.player())?,
            Request::Player { slot, reconnect } => {
                if reconnect {
                    self.reconnect(slot)?
                } else {
                    self.switch_player(slot)?
                }
            }
            Request::Open { index } => self.open(index)?,
            Request::Dispatch { generation, index } => self.dispatch(generation, index)?,
            Request::Pressed { generation, index } => {
                // A release has no target. The window and gesture owner were
                // checked above, even if a peer has since changed the input map.
                let generation = if index.is_none() {
                    u32::try_from(self.generation()).map_err(|_| "input generation exhausted")?
                } else {
                    generation
                };
                return self.set_pressed(generation, index);
            }
            Request::Press {
                generation,
                index,
                point,
                shift,
            } => self.press(generation, index, point, shift)?,
            Request::Secondary {
                generation,
                point,
                shift,
            } => {
                if !self.secondary_press(generation, point, shift)? {
                    return Ok(None);
                }
            }
            Request::Drag {
                generation,
                index,
                start,
                end,
                phase,
            } => self.drag(generation, index, start, end, phase)?,
            Request::Hover {
                generation,
                point,
                scroll,
            } => {
                return match (point, scroll) {
                    (point, [0, 0]) => self.hover(generation, point),
                    (Some(point), delta) => self.scroll(generation, point, delta),
                    (None, _) => Ok(None),
                };
            }
            Request::Focus { generation, index } => return self.focus(generation, index),
            Request::Navigate { generation, key } => return self.navigate(generation, key),
            Request::Submit { generation, values } => self.form(generation, Some(values))?,
            Request::Cancel { generation } => self.form(generation, None)?,
            Request::Advance { millis } => self.advance(millis)?,
            Request::Pause { paused } => {
                if self.paused == paused {
                    return Ok(None);
                }
                self.paused = paused;
            }
            Request::Motion { reduced } => self.reduce_motion(reduced),
            Request::Locale { tag } => self.set_client_locale(&tag)?,
            Request::WorldRay {
                generation,
                origin,
                direction,
                gesture,
            } => return self.world_gesture(generation, origin, direction, gesture),
            Request::Reset {} => self.reset(),
            Request::Recover {} => return self.recover(client).map(Some),
        }
        self.render().map(Some)
    }
}
