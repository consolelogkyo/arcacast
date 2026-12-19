//! Perfil e contatos salvos localmente em %APPDATA%\ArcaCast (JSON).

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub nick: String,
    pub color: String,
}

impl Default for Profile {
    fn default() -> Self {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "Arca".into());
        Self { nick: user, color: "#FF5500".into() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Contact {
    /// EndpointId em hexadecimal.
    pub id: String,
    pub nick: String,
    pub color: String,
    /// Já houve uma conexão de presença completa (o outro lado também nos tem). `false` = pedido de
    /// amizade enviado e ainda sem resposta. Contatos de versões antigas contam como confirmados.
    #[serde(default = "yes")]
    pub confirmed: bool,
    /// Identificação do nosso pedido de amizade (muda cada vez que a pessoa é adicionada de novo).
    #[serde(default)]
    pub request: u64,
}

/// O que lembramos de quem teve o pedido recusado (ou foi removido dos contatos).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Refusal {
    /// Pedido já respondido. O app da pessoa continua repetindo ele sozinho.
    #[serde(default)]
    pub request: Option<u64>,
    #[serde(default)]
    pub times: u8,
}

/// Depois de tantas recusas, pedidos novos da mesma pessoa não aparecem mais.
pub const MAX_REFUSALS: u8 = 3;

fn yes() -> bool {
    true
}

fn default_relay_slots() -> u8 {
    2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    /// Pergunta ao usuário se quer minimizar na bandeja ou fechar tudo.
    #[default]
    Ask,
    /// Minimiza direto para os ícones ocultos da bandeja.
    Tray,
    /// Encerra completamente o aplicativo.
    Quit,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Store {
    pub profile: Profile,
    pub contacts: Vec<Contact>,
    /// Legado (até v0.4): quantos espectadores repassar. Desde a v0.5.0 o repasse é automático
    /// (`commands::AUTO_RELAY_SLOTS`); o campo fica só para ler `store.json` antigos.
    #[serde(default = "default_relay_slots")]
    pub relay_slots: u8,
    /// Comportamento ao fechar a janela principal (X / Alt+F4).
    #[serde(default)]
    pub close_action: CloseAction,
    /// Pedidos de amizade recusados e contatos removidos (EndpointId em hex): só voltam a aparecer se a
    /// pessoa pedir de novo (ver `refused`).
    #[serde(default)]
    pub ignored: Vec<String>,
    /// Detalhe de cada `ignored`, para reconhecer quando a pessoa pede de novo.
    #[serde(default)]
    pub refused: std::collections::HashMap<String, Refusal>,
    /// Instala sozinho as versões novas publicadas no GitHub (quando não está numa sala).
    #[serde(default = "yes")]
    pub auto_update: bool,
    /// Modo de encoder que funcionou por "placa / driver" (ex.: GPUs antigas precisam do compatível).
    /// Driver atualizado = chave nova = tenta o modo normal de novo.
    #[serde(default)]
    pub encoder_modes: std::collections::HashMap<String, String>,
    /// Status escolhido (Online, Ausente, Ocupado ou Offline).
    #[serde(default)]
    pub availability: arca_proto::Availability,
    /// Minutos sem mexer no PC para virar "Ausente" sozinho (0 = nunca).
    #[serde(default = "default_auto_away")]
    pub auto_away_min: u8,
    /// Posição e aparência do aviso "AO VIVO".
    #[serde(default)]
    pub overlay: crate::social::OverlayCfg,
    /// Quem assiste pode desenhar e pingar na nossa transmissão.
    #[serde(default = "yes")]
    pub marks_allowed: bool,
}

fn default_auto_away() -> u8 {
    10
}

impl Default for Store {
    fn default() -> Self {
        Self {
            profile: Profile::default(),
            contacts: Vec::new(),
            relay_slots: default_relay_slots(),
            close_action: CloseAction::Ask,
            ignored: Vec::new(),
            refused: Default::default(),
            auto_update: true,
            encoder_modes: Default::default(),
            availability: Default::default(),
            auto_away_min: default_auto_away(),
            overlay: Default::default(),
            marks_allowed: true,
        }
    }
}

/// `ARCA_PROFILE` separa identidade e dados (útil para rodar duas instâncias de teste).
fn path() -> PathBuf {
    let name = match std::env::var("ARCA_PROFILE") {
        Ok(p) if !p.is_empty() => format!("store-{p}.json"),
        _ => "store.json".into(),
    };
    arca_net::identity::data_dir().join(name)
}

impl Store {
    /// O pedido de amizade de quem não é contato deve aparecer? Um pedido já recusado não volta, mas um
    /// novo volta (até `MAX_REFUSALS`). Também diz se algo mudou e precisa ser salvo.
    pub fn admits_request(&mut self, id: &str, request: Option<u64>) -> (bool, bool) {
        if !self.ignored.iter().any(|x| x == id) {
            return (true, false);
        }
        let Some(request) = request else { return (false, false) };
        let r = self.refused.entry(id.to_string()).or_default();
        match r.request {
            // Recusado sem sabermos qual era o pedido (versão antiga): este vira a referência.
            None => {
                r.request = Some(request);
                (false, true)
            }
            Some(last) => (last != request && r.times < MAX_REFUSALS, false),
        }
    }

    /// Não mostrar mais o pedido `request` desta pessoa.
    pub fn refuse(&mut self, id: &str, request: Option<u64>, count: bool) {
        if !self.ignored.iter().any(|x| x == id) {
            self.ignored.push(id.to_string());
        }
        let r = self.refused.entry(id.to_string()).or_default();
        r.request = request.or(r.request);
        r.times = r.times.saturating_add(count as u8);
    }

    /// A pessoa foi adicionada por nós: esquece recusas antigas.
    pub fn forgive(&mut self, id: &str) {
        self.ignored.retain(|x| x != id);
        self.refused.remove(id);
    }

    pub fn load() -> Self {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let p = path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_request_only_returns_when_asked_again() {
        let mut s = Store::default();
        assert!(s.admits_request("ana", Some(10)).0);
        s.refuse("ana", Some(10), true);
        // O app da pessoa repete o mesmo pedido sozinho.
        assert!(!s.admits_request("ana", Some(10)).0);
        // Ela pediu de novo.
        assert!(s.admits_request("ana", Some(11)).0);
        s.refuse("ana", Some(11), true);
        s.refuse("ana", Some(12), true);
        assert!(!s.admits_request("ana", Some(13)).0, "3 recusas encerram o assunto");
        s.forgive("ana");
        assert!(s.admits_request("ana", Some(13)).0);

        // Recusa feita numa versão antiga: o primeiro pedido identificado é o que já estava lá.
        s.ignored.push("beto".into());
        assert!(!s.admits_request("beto", None).0);
        assert_eq!(s.admits_request("beto", Some(1)), (false, true));
        assert!(s.admits_request("beto", Some(2)).0);
    }
}
