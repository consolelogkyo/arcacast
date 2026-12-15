//! Rede P2P do ArcaCast sobre iroh (QUIC com hole punching; relays públicos só para sinalização).

pub mod congestion;
pub mod identity;
pub mod media;
pub mod playout;
pub mod presence;
pub mod probe;
pub mod room;

use std::sync::Arc;

use anyhow::Result;
use iroh::endpoint::{presets, QuicTransportConfig};
use iroh::{Endpoint, SecretKey};

/// ALPN da sonda de conectividade.
pub const ALPN_PROBE: &[u8] = b"arcacast/probe/1";

/// Ajustes do QUIC para vídeo ao vivo (ver `congestion` para o porquê do controle próprio).
pub fn transport_config() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .congestion_controller_factory(Arc::new(congestion::LiveConfig))
        // Cada quadro é um stream e só libera a vaga quando confirmado: com ping alto são dezenas em voo.
        .max_concurrent_uni_streams(512u32.into())
        .build()
}

/// Cria o endpoint com descoberta pela DNS da n0 e relays públicos padrão.
pub async fn bind(secret: SecretKey, alpns: Vec<Vec<u8>>) -> Result<Endpoint> {
    let ep = Endpoint::builder(presets::N0).secret_key(secret).alpns(alpns).transport_config(transport_config()).bind().await?;
    Ok(ep)
}

/// Testes: endpoints só em localhost, que se acham por uma lista em memória. Antes usavam a DNS da n0 e
/// falhavam quando ela demorava a publicar o endereço ou quando não havia internet.
#[cfg(test)]
pub(crate) async fn bind_online(secret: SecretKey, alpns: Vec<Vec<u8>>) -> Endpoint {
    use iroh::address_lookup::memory::MemoryLookup;
    static KNOWN: std::sync::LazyLock<MemoryLookup> = std::sync::LazyLock::new(MemoryLookup::new);
    let ep = Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .alpns(alpns)
        .transport_config(transport_config())
        .relay_mode(iroh::RelayMode::Disabled)
        .address_lookup(KNOWN.clone())
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .expect("endereço")
        .bind()
        .await
        .expect("bind");
    KNOWN.add_endpoint_info(iroh::EndpointAddr::new(ep.id()).with_ip_addr(ep.bound_sockets()[0]));
    ep
}

/// Descrição curta do caminho em uso por uma conexão.
pub fn describe_paths(conn: &iroh::endpoint::Connection) -> String {
    let paths = conn.paths();
    let mut parts = Vec::new();
    for p in paths.iter() {
        let kind = if p.is_relay() { "RELAY" } else { "DIRETO" };
        let sel = if p.is_selected() { "*" } else { " " };
        parts.push(format!("{sel}{kind} {:?} rtt={:.1}ms", p.remote_addr(), p.rtt().as_secs_f64() * 1000.0));
    }
    if parts.is_empty() {
        "sem caminhos".into()
    } else {
        parts.join(" | ")
    }
}

/// O caminho selecionado é direto (UDP/IP, sem relay)?
pub fn is_direct(conn: &iroh::endpoint::Connection) -> bool {
    conn.paths().iter().any(|p| p.is_selected() && p.is_ip())
}

/// RTT atual em milissegundos do caminho selecionado.
pub fn path_rtt_ms(conn: &iroh::endpoint::Connection) -> f64 {
    conn.paths().iter().filter(|p| p.is_selected()).map(|p| p.rtt().as_secs_f64() * 1000.0).next().unwrap_or(0.0)
}
