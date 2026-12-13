use crate::manager::{Failure, Result};
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, Serialize)]
pub struct Activity {
    pub active_calls: usize,
    pub last_call: Option<LastCall>,
}

#[derive(Clone, Serialize)]
pub struct LastCall {
    tool: &'static str,
    timestamp: u64,
}

struct State {
    enabled: bool,
    activity: Activity,
}

pub struct Bridge {
    disabled_file: PathBuf,
    state: Mutex<State>,
}

#[derive(Serialize)]
pub struct BridgeStatus {
    supported: bool,
    enabled: bool,
    available: bool,
    #[serde(flatten)]
    activity: Activity,
}

// The file's presence is the saved off switch. A missing preference preserves
// agent access for installations created before the switch existed.
impl Bridge {
    pub fn load(config: &Path) -> io::Result<Self> {
        let disabled_file = config.join("agent-access.disabled");
        let enabled = !disabled_file.try_exists()?;
        Ok(Self {
            disabled_file,
            state: Mutex::new(State {
                enabled,
                activity: Activity::default(),
            }),
        })
    }

    pub fn status(&self, available: bool) -> BridgeStatus {
        let state = self.state.lock().unwrap();
        BridgeStatus {
            supported: cfg!(unix),
            enabled: state.enabled && cfg!(unix),
            available,
            activity: state.activity.clone(),
        }
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<()> {
        if !cfg!(unix) {
            return Err(Failure::new(
                "unsupported_platform",
                "The local bridge requires Unix sockets.",
            ));
        }
        let mut state = self.state.lock().unwrap();
        if state.enabled == enabled {
            return Ok(());
        }

        let result = if enabled {
            match fs::remove_file(&self.disabled_file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        } else {
            fs::File::create(&self.disabled_file).map(drop)
        };
        result.map_err(|e| {
            Failure::new(
                "preference_error",
                format!("Could not save the agent access setting: {e}"),
            )
        })?;
        state.enabled = enabled;
        Ok(())
    }

    #[cfg(unix)]
    pub fn admit(&self, tool: &'static str) -> Result<Call<'_>> {
        let mut state = self.state.lock().unwrap();
        if !state.enabled {
            return Err(Failure::new(
                "mcp_disabled",
                "Agent access is off. Turn it on in DevHub’s MCP tab to use this tool.",
            ));
        }
        state.activity.active_calls += 1;
        state.activity.last_call = Some(LastCall {
            tool,
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        });
        Ok(Call(self))
    }
}

#[cfg(unix)]
pub struct Call<'a>(&'a Bridge);

#[cfg(unix)]
impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().activity.active_calls -= 1;
    }
}
