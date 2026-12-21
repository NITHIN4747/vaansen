use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResidencyError {
    #[error("model '{id}' ({peak_ram_mb} MB) exceeds hard residency cap ({cap_mb} MB)")]
    ExceedsCap {
        id: String,
        peak_ram_mb: u64,
        cap_mb: u64,
    },
    #[error("insufficient system MemAvailable: {available_mb} MB < required {required_mb} MB")]
    InsufficientSystemMemory { available_mb: u64, required_mb: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum UnloadTarget {
    Ollama { model: String },
    LlamaServer { model_id: String },
    LocalWorker { id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSlot {
    pub id: String,
    pub peak_ram_mb: u64,
    pub pinned: bool,
    pub last_used_ms: u64,
    pub unload_target: UnloadTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidencySnapshot {
    pub loaded_models: Vec<ModelSlot>,
    pub weights_ram_mb: u64,
    pub residency_cap_mb: u64,
    pub mem_available_mb: Option<u64>,
    pub platform_profile: Option<String>,
}

#[derive(Debug)]
pub struct ResidencyManager {
    cap_mb: u64,
    min_mem_available_mb: u64,
    loaded: HashMap<String, ModelSlot>,
}

impl ResidencyManager {
    #[must_use]
    pub fn new(cap_mb: u64, min_mem_available_mb: u64) -> Self {
        Self {
            cap_mb,
            min_mem_available_mb,
            loaded: HashMap::new(),
        }
    }

    #[must_use]
    pub fn weights_ram_mb(&self) -> u64 {
        self.loaded.values().map(|m| m.peak_ram_mb).sum()
    }

    pub fn ensure_capacity(
        &mut self,
        incoming: ModelSlot,
        mem_available_mb: Option<u64>,
    ) -> Result<Vec<UnloadTarget>, ResidencyError> {
        if let Some(existing) = self.loaded.get_mut(&incoming.id) {
            existing.last_used_ms = incoming.last_used_ms;
            return Ok(Vec::new());
        }

        if incoming.peak_ram_mb > self.cap_mb {
            return Err(ResidencyError::ExceedsCap {
                id: incoming.id,
                peak_ram_mb: incoming.peak_ram_mb,
                cap_mb: self.cap_mb,
            });
        }

        let mut evicted = Vec::new();
        while self.weights_ram_mb().saturating_add(incoming.peak_ram_mb) > self.cap_mb {
            let Some(victim_id) = self
                .loaded
                .values()
                .filter(|m| !m.pinned)
                .min_by_key(|m| m.last_used_ms)
                .map(|m| m.id.clone())
            else {
                return Err(ResidencyError::ExceedsCap {
                    id: incoming.id,
                    peak_ram_mb: incoming.peak_ram_mb,
                    cap_mb: self.cap_mb,
                });
            };
            if let Some(victim) = self.loaded.remove(&victim_id) {
                evicted.push(victim.unload_target);
            }
        }

        if let Some(avail) = mem_available_mb {
            let freed_mb: u64 = 0; // Evictions happen asynchronously via caller before load.
            if avail.saturating_add(freed_mb) < self.min_mem_available_mb && evicted.is_empty() {
                return Err(ResidencyError::InsufficientSystemMemory {
                    available_mb: avail,
                    required_mb: self.min_mem_available_mb,
                });
            }
        }

        self.loaded.insert(incoming.id.clone(), incoming);
        Ok(evicted)
    }

    pub fn mark_unloaded(&mut self, id: &str) {
        self.loaded.remove(id);
    }

    #[must_use]
    pub fn snapshot(&self) -> ResidencySnapshot {
        let mut loaded_models: Vec<ModelSlot> = self.loaded.values().cloned().collect();
        loaded_models.sort_by(|a, b| a.id.cmp(&b.id));
        ResidencySnapshot {
            loaded_models,
            weights_ram_mb: self.weights_ram_mb(),
            residency_cap_mb: self.cap_mb,
            mem_available_mb: read_mem_available_mb(),
            platform_profile: read_acpi_platform_profile(),
        }
    }
}

#[must_use]
pub fn parse_meminfo_available_mb(meminfo: &str) -> Option<u64> {
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

#[must_use]
pub fn read_mem_available_mb() -> Option<u64> {
    let raw = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_meminfo_available_mb(&raw)
}

#[must_use]
pub fn read_acpi_platform_profile() -> Option<String> {
    let raw = std::fs::read_to_string("/sys/firmware/acpi/platform_profile").ok()?;
    let trimmed = raw.trim().to_owned();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_meminfo_available_mb() {
        let sample = "MemTotal:       16000000 kB\nMemFree:         2000000 kB\nMemAvailable:    8388608 kB\n";
        assert_eq!(parse_meminfo_available_mb(sample), Some(8192));
    }

    #[test]
    fn lru_evicts_idle_models_above_8192_mb_cap() {
        let mut mgr = ResidencyManager::new(8192, 2048);

        let parakeet = ModelSlot {
            id: "parakeet-tamil-kili".to_owned(),
            peak_ram_mb: 2800,
            pinned: false,
            last_used_ms: 100,
            unload_target: UnloadTarget::LocalWorker {
                id: "parakeet".to_owned(),
            },
        };
        let kokoro = ModelSlot {
            id: "kokoro-int8".to_owned(),
            peak_ram_mb: 400,
            pinned: true,
            last_used_ms: 50,
            unload_target: UnloadTarget::LocalWorker {
                id: "kokoro".to_owned(),
            },
        };
        let qwen2b = ModelSlot {
            id: "qwen3.5:2b".to_owned(),
            peak_ram_mb: 2200,
            pinned: false,
            last_used_ms: 200,
            unload_target: UnloadTarget::LlamaServer {
                model_id: "qwen3.5:2b".to_owned(),
            },
        };

        assert!(
            mgr.ensure_capacity(kokoro, Some(8000))
                .expect("kokoro")
                .is_empty()
        );
        assert!(
            mgr.ensure_capacity(parakeet, Some(8000))
                .expect("parakeet")
                .is_empty()
        );
        assert!(
            mgr.ensure_capacity(qwen2b, Some(8000))
                .expect("qwen2b")
                .is_empty()
        );
        assert_eq!(mgr.weights_ram_mb(), 5400);

        // Loading qwen2.5-coder:7b (5200 MB) would total 10600 MB > 8192 MB;
        // evicts parakeet (2800 MB, oldest unpinned), leaving kokoro (400) + qwen2b (2200) + coder7b (5200) = 7800 MB.
        let coder7b = ModelSlot {
            id: "qwen2.5-coder:7b".to_owned(),
            peak_ram_mb: 5200,
            pinned: false,
            last_used_ms: 300,
            unload_target: UnloadTarget::Ollama {
                model: "qwen2.5-coder:7b".to_owned(),
            },
        };
        let evicted = mgr.ensure_capacity(coder7b, Some(8000)).expect("coder7b");
        assert_eq!(
            evicted,
            vec![UnloadTarget::LocalWorker {
                id: "parakeet".to_owned()
            }]
        );
        assert!(mgr.weights_ram_mb() <= 8192);
        assert_eq!(mgr.weights_ram_mb(), 7800);
    }
}
