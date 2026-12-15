// Explica, sem termos técnicos, por que às vezes não dá para ligar um PC direto no outro.
import { useState } from 'react';
import { Chevron } from '../icons';

export function PathHelpText({ name }: { name: string }) {
  return (
    <>
      <p>
        No ArcaCast a imagem vai direto do PC de {name} para o seu, sem passar por um servidor. Às vezes o roteador ou o
        provedor de um dos lados não deixa essa ligação ser feita. <b>Não é falta de velocidade:</b> sites, jogos e o Discord
        funcionam normalmente, porque eles passam por servidores.
      </p>
      <p>É mais comum no 4G/5G, em VPN, em redes de empresa ou faculdade e em provedores que dividem o mesmo endereço entre vários clientes.</p>
      <p><b>O que o ArcaCast faz sozinho:</b> continua tentando e, quando outra pessoa da sala consegue falar com os dois, a imagem passa por ela.</p>
      <p><b>O que costuma resolver:</b> desligar a VPN, trocar o 4G pelo Wi-Fi ou cabo, ligar a opção UPnP no roteador, ou chamar mais um amigo para a sala.</p>
    </>
  );
}

export function PathHelp({ name }: { name: string }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="path-help">
      <button className={`disclosure ${open ? 'open' : ''}`} onClick={() => setOpen((o) => !o)}><Chevron /> Por que isso acontece?</button>
      {open && <div className="path-help-text"><PathHelpText name={name} /></div>}
    </div>
  );
}
