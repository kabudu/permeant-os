use super::*;
use openraft::{
    error::{InstallSnapshotError, RPCError, RaftError, Unreachable},
    network::RPCOption,
    raft::*,
    RaftNetwork, RaftNetworkFactory,
};
use serde::de::DeserializeOwned;

#[derive(Clone)]
pub(super) struct Network {
    pub client: reqwest::Client,
    pub roster: String,
    pub addresses: [SocketAddrV4; 3],
}
pub(super) struct Peer(Network, u64);
impl RaftNetworkFactory<Kind> for Network {
    type Network = Peer;
    async fn new_client(&mut self, target: u64, _: &BasicNode) -> Peer {
        Peer(self.clone(), target)
    }
}
type Rpc<E> = RPCError<u64, BasicNode, RaftError<u64, E>>;
impl Peer {
    async fn send<O: DeserializeOwned>(
        &self,
        path: &str,
        data: impl Serialize,
    ) -> Result<O, Unreachable> {
        let run = async {
            let addr = self
                .0
                .addresses
                .get(self.1.wrapping_sub(1) as usize)
                .context("unknown voter")?;
            let mut res = self
                .0
                .client
                .post(format!("https://{addr}/{path}"))
                .header("x-permeant-roster", &self.0.roster)
                .header("x-permeant-target", self.1)
                .json(&data)
                .send()
                .await?
                .error_for_status()?;
            let mut bytes = vec![];
            while let Some(chunk) = res.chunk().await? {
                ensure!(bytes.len() + chunk.len() <= 65536, "large peer response");
                bytes.extend_from_slice(&chunk);
            }
            Ok::<_, anyhow::Error>(serde_json::from_slice(&bytes)?)
        };
        run.await
            .map_err(|e| Unreachable::new(&std::io::Error::other(e.to_string())))
    }
}
impl RaftNetwork<Kind> for Peer {
    async fn append_entries(
        &mut self,
        rpc: AppendEntriesRequest<Kind>,
        _: RPCOption,
    ) -> Result<AppendEntriesResponse<u64>, Rpc<openraft::error::Infallible>> {
        self.send("append", rpc)
            .await
            .map_err(RPCError::Unreachable)
    }
    async fn vote(
        &mut self,
        rpc: VoteRequest<u64>,
        _: RPCOption,
    ) -> Result<VoteResponse<u64>, Rpc<openraft::error::Infallible>> {
        self.send("vote", rpc).await.map_err(RPCError::Unreachable)
    }
    async fn install_snapshot(
        &mut self,
        rpc: InstallSnapshotRequest<Kind>,
        _: RPCOption,
    ) -> Result<InstallSnapshotResponse<u64>, Rpc<InstallSnapshotError>> {
        self.send("snapshot", rpc)
            .await
            .map_err(RPCError::Unreachable)
    }
}
