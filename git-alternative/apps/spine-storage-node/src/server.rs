use crate::backend::StorageBackend;
use anyhow::{Context, Result};
use spine_cluster::heartbeat::NodeHeartbeat;
use spine_cluster::node::NodeStatus;
use spine_cluster::protocol::{
    ClusterRpcRequest, ClusterRpcResponse, MAX_CLUSTER_RPC_FRAME_BYTES,
    MAX_REMOTE_PARTICIPANT_PAYLOAD_BYTES,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout, Duration};

const RPC_IO_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_STORAGE_CONNECTIONS: usize = 512;

pub struct StorageNodeServer {
    node_id: String,
    listen_addr: String,
    coordinator_addr: Option<String>,
    backend: Arc<dyn StorageBackend>,
    running: Arc<AtomicBool>,
}

impl StorageNodeServer {
    pub fn new(
        node_id: String,
        listen_addr: String,
        coordinator_addr: Option<String>,
        backend: Arc<dyn StorageBackend>,
    ) -> Self {
        Self {
            node_id,
            listen_addr,
            coordinator_addr,
            backend,
            running: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn shutdown(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    pub async fn run(&self) -> Result<()> {
        let listener = TcpListener::bind(&self.listen_addr)
            .await
            .with_context(|| format!("Binding to {}", self.listen_addr))?;

        println!(
            "Storage node '{}' listening on {}",
            self.node_id, self.listen_addr
        );

        // Spawn heartbeat task if coordinator configured
        if let Some(coord_addr) = &self.coordinator_addr {
            let node_id = self.node_id.clone();
            let backend = Arc::clone(&self.backend);
            let coord = coord_addr.clone();
            let running = Arc::clone(&self.running);

            tokio::spawn(async move {
                let mut gen = 1u64;
                while running.load(Ordering::SeqCst) {
                    if let Ok(cap) = backend.get_capacity() {
                        let hb = NodeHeartbeat::new(
                            node_id.clone(),
                            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
                            gen,
                            cap,
                            0,
                            0,
                            0,
                            NodeStatus::Healthy,
                        );
                        let _ = send_rpc_request(&coord, &ClusterRpcRequest::Heartbeat(hb)).await;
                    }
                    gen += 1;
                    sleep(Duration::from_secs(2)).await;
                }
            });
        }

        let connection_semaphore = Arc::new(Semaphore::new(MAX_STORAGE_CONNECTIONS));

        while self.running.load(Ordering::SeqCst) {
            tokio::select! {
                res = listener.accept() => {
                    match res {
                        Ok((stream, _peer)) => {
                            let permit = match connection_semaphore.clone().try_acquire_owned() {
                                Ok(p) => p,
                                Err(_) => {
                                    eprintln!("Storage node connection rejected: max concurrent connections ({}) reached", MAX_STORAGE_CONNECTIONS);
                                    continue;
                                }
                            };
                            let backend = Arc::clone(&self.backend);
                            let node_id = self.node_id.clone();
                            tokio::spawn(async move {
                                let _permit = permit;
                                let _ = handle_connection(stream, backend, node_id).await;
                            });
                        }
                        Err(e) => {
                            eprintln!("Accept error: {}", e);
                        }
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(100)) => {
                    if !self.running.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
        }

        println!("Storage node '{}' shutdown complete.", self.node_id);
        Ok(())
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    backend: Arc<dyn StorageBackend>,
    _node_id: String,
) -> Result<()> {
    // Read length-delimited frame: 4 bytes big-endian length + JSON
    let mut len_buf = [0u8; 4];
    timeout(RPC_IO_TIMEOUT, stream.read_exact(&mut len_buf))
        .await
        .context("Timed out reading storage RPC frame header")??;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_CLUSTER_RPC_FRAME_BYTES {
        anyhow::bail!(
            "Storage RPC frame size {} bytes exceeds bound {}",
            len,
            MAX_CLUSTER_RPC_FRAME_BYTES
        );
    }

    let mut body = vec![0u8; len];
    timeout(RPC_IO_TIMEOUT, stream.read_exact(&mut body))
        .await
        .context("Timed out reading storage RPC frame body")??;

    let req = ClusterRpcRequest::from_bytes(&body)?;
    let resp = match req {
        ClusterRpcRequest::PreparePush {
            transaction_id,
            repo_id,
            ownership_epoch,
            proposed_generation: _,
            pack_id,
            pack_checksum,
            pack_bytes,
            index_bytes,
        } => {
            match backend.stage_pack(
                &transaction_id,
                &repo_id,
                ownership_epoch,
                &pack_id,
                &pack_checksum,
                &pack_bytes,
                &index_bytes,
            ) {
                Ok(_) => ClusterRpcResponse::PrepareAck {
                    transaction_id,
                    prepared: true,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::CommitPush {
            transaction_id,
            repo_id,
            ownership_epoch,
            new_generation,
        } => {
            match backend.commit_pack(&transaction_id, &repo_id, ownership_epoch, new_generation) {
                Ok(_) => ClusterRpcResponse::CommitAck {
                    transaction_id,
                    committed_generation: new_generation,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::AbortPush {
            transaction_id,
            repo_id: _,
            ownership_epoch: _,
            reason: _,
        } => match backend.abort_pack(&transaction_id) {
            Ok(_) => ClusterRpcResponse::AbortAck { transaction_id },
            Err(e) => ClusterRpcResponse::Error(e.to_string()),
        },
        ClusterRpcRequest::ReplicatePack {
            repo_id,
            pack_id,
            pack_checksum,
            pack_bytes,
            index_bytes,
        } => {
            match backend.ingest_replicated_pack(
                &repo_id,
                &pack_id,
                &pack_checksum,
                &pack_bytes,
                &index_bytes,
            ) {
                Ok(_) => ClusterRpcResponse::ReplicateAck {
                    pack_id,
                    verified: true,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::InspectRepository { repo_id } => {
            let gen = backend.get_generation(&repo_id).unwrap_or(0);
            let packs = backend.list_packs(&repo_id).unwrap_or_default();
            let healthy = backend.verify_repository(&repo_id).unwrap_or(false);
            ClusterRpcResponse::InspectResult {
                repo_id,
                generation: gen,
                packs,
                is_healthy: healthy,
            }
        }
        ClusterRpcRequest::RepairPack {
            repo_id,
            pack_id,
            pack_checksum,
            pack_bytes,
            index_bytes,
        } => {
            match backend.ingest_replicated_pack(
                &repo_id,
                &pack_id,
                &pack_checksum,
                &pack_bytes,
                &index_bytes,
            ) {
                Ok(_) => ClusterRpcResponse::RepairAck {
                    pack_id,
                    success: true,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::StoreChunk {
            chunk_hash,
            chunk_bytes,
        } => match backend.store_chunk(&chunk_hash, &chunk_bytes) {
            Ok(_) => ClusterRpcResponse::StoreChunkAck {
                chunk_hash,
                success: true,
            },
            Err(e) => ClusterRpcResponse::Error(e.to_string()),
        },
        ClusterRpcRequest::GetChunk { chunk_hash } => match backend.get_chunk(&chunk_hash) {
            Ok(bytes) => ClusterRpcResponse::GetChunkAck {
                chunk_hash,
                chunk_bytes: bytes,
            },
            Err(e) => ClusterRpcResponse::Error(e.to_string()),
        },
        ClusterRpcRequest::StoreManifest {
            manifest_id,
            manifest_bytes,
        } => match backend.store_manifest(&manifest_id, &manifest_bytes) {
            Ok(_) => ClusterRpcResponse::StoreManifestAck {
                manifest_id,
                success: true,
            },
            Err(e) => ClusterRpcResponse::Error(e.to_string()),
        },
        ClusterRpcRequest::GetManifest { manifest_id } => {
            match backend.get_manifest(&manifest_id) {
                Ok(bytes) => ClusterRpcResponse::GetManifestAck {
                    manifest_id,
                    manifest_bytes: bytes,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::EnterMaintenanceBarrier { fencing_generation } => {
            match backend.enter_maintenance(fencing_generation) {
                Ok(_) => ClusterRpcResponse::MaintenanceBarrierAck { success: true },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::ExitMaintenanceBarrier { fencing_generation } => {
            match backend.exit_maintenance(fencing_generation) {
                Ok(_) => ClusterRpcResponse::MaintenanceBarrierAck { success: true },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::QueryMaintenanceStatus => {
            let (in_maintenance, fencing_generation, active_writers) =
                backend.get_maintenance_status();
            ClusterRpcResponse::MaintenanceStatus {
                in_maintenance,
                fencing_generation,
                active_writers,
                node_id: Some(backend.node_id().to_string()),
            }
        }
        ClusterRpcRequest::CaptureVolumeSnapshot {
            snapshot_id,
            fencing_generation,
        } => match backend.capture_volume_snapshot(&snapshot_id, fencing_generation) {
            Ok((manifest, payload_bytes)) => {
                if payload_bytes.len() > MAX_REMOTE_PARTICIPANT_PAYLOAD_BYTES {
                    ClusterRpcResponse::Error(format!(
                        "Captured storage node snapshot payload ({} bytes) exceeds MAX_REMOTE_PARTICIPANT_PAYLOAD_BYTES ({} bytes)",
                        payload_bytes.len(),
                        MAX_REMOTE_PARTICIPANT_PAYLOAD_BYTES
                    ))
                } else {
                    ClusterRpcResponse::VolumeSnapshotCaptured {
                        manifest,
                        payload_bytes,
                    }
                }
            }
            Err(e) => ClusterRpcResponse::Error(e.to_string()),
        },
        ClusterRpcRequest::StageVolumeRestore {
            snapshot_id,
            fencing_generation,
            manifest,
            payload_bytes,
        } => {
            if payload_bytes.len() > MAX_REMOTE_PARTICIPANT_PAYLOAD_BYTES {
                ClusterRpcResponse::Error(format!(
                    "Staged storage node snapshot payload ({} bytes) exceeds MAX_REMOTE_PARTICIPANT_PAYLOAD_BYTES ({} bytes)",
                    payload_bytes.len(),
                    MAX_REMOTE_PARTICIPANT_PAYLOAD_BYTES
                ))
            } else {
                match backend.stage_volume_restore_with_manifest(
                    &snapshot_id,
                    fencing_generation,
                    Some(&manifest),
                    &payload_bytes,
                ) {
                    Ok(ack) => ClusterRpcResponse::VolumeRestoreStaged {
                        snapshot_id,
                        success: true,
                        acknowledgement: Some(ack),
                    },
                    Err(e) => ClusterRpcResponse::Error(e.to_string()),
                }
            }
        }
        ClusterRpcRequest::CommitVolumeRestore {
            snapshot_id,
            fencing_generation,
        } => match backend.commit_volume_restore(&snapshot_id, fencing_generation) {
            Ok(_) => ClusterRpcResponse::VolumeRestoreCommitted {
                snapshot_id,
                success: true,
            },
            Err(e) => ClusterRpcResponse::Error(e.to_string()),
        },
        ClusterRpcRequest::RollbackVolumeRestore { snapshot_id } => {
            match backend.rollback_volume_restore(&snapshot_id) {
                Ok(_) => ClusterRpcResponse::VolumeRestoreRolledBack {
                    snapshot_id,
                    success: true,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::FinalizeVolumeRestore { snapshot_id } => {
            match backend.finalize_volume_restore(&snapshot_id) {
                Ok(_) => ClusterRpcResponse::VolumeRestoreFinalized {
                    snapshot_id,
                    success: true,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        ClusterRpcRequest::QueryStagedVolumeRestore { snapshot_id } => {
            match backend.query_staged_volume_restore(&snapshot_id) {
                Ok(Some(ack)) => ClusterRpcResponse::StagedVolumeRestoreStatus {
                    snapshot_id,
                    prepared: ack.prepared,
                    acknowledgement: Some(ack),
                },
                Ok(None) => ClusterRpcResponse::StagedVolumeRestoreStatus {
                    snapshot_id,
                    prepared: false,
                    acknowledgement: None,
                },
                Err(e) => ClusterRpcResponse::Error(e.to_string()),
            }
        }
        _ => ClusterRpcResponse::Error("Unhandled storage node request".into()),
    };

    let resp_bytes = resp.to_bytes()?;
    if resp_bytes.len() > MAX_CLUSTER_RPC_FRAME_BYTES {
        anyhow::bail!(
            "Storage node RPC response frame ({} bytes) exceeds MAX_CLUSTER_RPC_FRAME_BYTES ({} bytes)",
            resp_bytes.len(),
            MAX_CLUSTER_RPC_FRAME_BYTES
        );
    }
    let resp_len = (resp_bytes.len() as u32).to_be_bytes();
    timeout(RPC_IO_TIMEOUT, async {
        stream.write_all(&resp_len).await?;
        stream.write_all(&resp_bytes).await?;
        stream.flush().await
    })
    .await
    .context("Timed out writing storage RPC response")??;

    Ok(())
}

pub async fn send_rpc_request(addr: &str, req: &ClusterRpcRequest) -> Result<ClusterRpcResponse> {
    let mut stream = timeout(RPC_IO_TIMEOUT, TcpStream::connect(addr))
        .await
        .with_context(|| format!("Timed out connecting to {}", addr))?
        .with_context(|| format!("Connecting to {}", addr))?;

    let req_bytes = req.to_bytes()?;
    let req_len = (req_bytes.len() as u32).to_be_bytes();
    let resp_body = timeout(RPC_IO_TIMEOUT, async {
        stream.write_all(&req_len).await?;
        stream.write_all(&req_bytes).await?;
        stream.flush().await?;

        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).await?;
        let resp_len = u32::from_be_bytes(len_buf) as usize;
        if resp_len == 0 || resp_len > MAX_CLUSTER_RPC_FRAME_BYTES {
            anyhow::bail!(
                "Storage RPC response frame size {} bytes exceeds bound {}",
                resp_len,
                MAX_CLUSTER_RPC_FRAME_BYTES
            );
        }

        let mut resp_body = vec![0u8; resp_len];
        stream.read_exact(&mut resp_body).await?;
        Ok::<Vec<u8>, anyhow::Error>(resp_body)
    })
    .await
    .with_context(|| format!("Timed out waiting for storage RPC response from {}", addr))??;

    let resp = ClusterRpcResponse::from_bytes(&resp_body)?;
    Ok(resp)
}
