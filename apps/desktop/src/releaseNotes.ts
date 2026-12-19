// Novidades de cada versão, escritas para quem usa o app (o histórico técnico fica em docs/CHANGELOG.md).
// Versão mais nova primeiro. Ao lançar uma versão, acrescente a entrada dela aqui.

export interface ReleaseNote {
  version: string;
  date: string;
  items: string[];
}

export const RELEASE_NOTES: ReleaseNote[] = [
  {
    version: '1.3.0',
    date: '19/12/2026',
    items: [
      'Chat da sala: abra a aba "Chat" na lateral para mandar mensagens e links para todo mundo da sala. Nada fica salvo: o chat some quando a sala fecha.',
      'Desenhe e pingue na tela de quem está transmitindo, com o lápis e o alvo na barra de cada tela. Some sozinho em poucos segundos, e quem transmite também vê, por cima da própria tela.',
      'Não quer desenhos na sua tela? Clique no lápis riscado no bloco "Sua tela". Para não ver os desenhos dos outros, vá em Ajustes > Assistir.',
      'Clima de Natal até 6 de janeiro: abertura natalina, luzinhas piscando, neve, gorros, o trenó do Papai Noel passando e sons de sininho. Clique no biscoito do rodapé! Não curtiu? Desligue em Ajustes > Aplicativo.',
      'Quem ainda está na 1.2.0 continua entrando na sala, mas não vê o chat nem os desenhos.',
    ],
  },
  {
    version: '1.2.0',
    date: '15/12/2026',
    items: [
      'Internet ruim ou ping alto: a imagem agora fica lisa. O ArcaCast atrasa um pouquinho ou baixa a qualidade só para quem precisa, em vez de travar.',
      'Troque a janela, a tela, a câmera ou o som de um programa sem parar a transmissão: "Trocar tela" e "Escolher apps", dentro da sala.',
      'Conversas: clique no balão no alto da janela para falar com qualquer amigo online, mesmo no meio de uma transmissão, e chamar para a sala. As mensagens vão direto de um PC para o outro e somem ao fechar o ArcaCast.',
      'Status Online, Ausente, Ocupado e Offline, embaixo do seu nome.',
      'Adicione alguém da sala aos contatos pelo ícone ao lado do nome. E, se um pedido de amizade for recusado, dá para pedir de novo.',
      'Quando o caminho direto até alguém demora a abrir, o ArcaCast continua tentando sozinho e explica o motivo.',
      'O aviso de que a qualidade baixou agora é pequeno e some sozinho.',
      'Ajustes de cara nova. Em "Aviso ao vivo" você escolhe onde e como aparece o aviso de que está transmitindo.',
      'Remover um contato agora pede confirmação.',
      'Funciona junto com quem está na 1.1.x, mas status e mensagens só aparecem entre quem já atualizou.',
    ],
  },
  {
    version: '1.1.1',
    date: '02/12/2026',
    items: [
      'A transmissão não cai mais quando a janela compartilhada muda de tamanho (por exemplo, um vídeo do navegador entrando e saindo da tela cheia).',
      'Ao entrar numa transmissão, a imagem aparece na hora, sem aquele segundo de tela preta.',
      'Quem tem internet boa não é mais rebaixado para 720p ou 480p logo depois de entrar ou trocar de qualidade.',
      'Se a webcam não ligar, o ArcaCast explica o motivo: bloqueada na privacidade do Windows (com um botão que abre a configuração certa) ou em uso por outro app.',
      'Funciona junto com quem ainda está na 1.1.0.',
    ],
  },
  {
    version: '1.1.0',
    date: '02/12/2026',
    items: [
      'Nova qualidade 720p para quem assiste: no botão de qualidade da tela, escolha Original, 720p ou 480p. A troca acontece na hora, sem reconectar.',
      'Se a sua internet não der conta da qualidade original, o ArcaCast baixa só a sua tela, primeiro para 720p e, se ainda não der, para 480p. Quando a rede melhora, ela volta sozinha, um passo de cada vez, até a original.',
      'A transmissão não cai mais para uns 26 fps depois de alguns segundos ao vivo.',
      'Importante: todo mundo na sala precisa estar na versão 1.1.0 para se conectar. O ArcaCast se atualiza sozinho quando você não está numa sala.',
    ],
  },
  {
    version: '1.0.1',
    date: '28/11/2026',
    items: [
      'Salas com senha: ao criar a sala ou transmitir, defina uma senha. Quem entrar precisa digitá-la, e quem errar 5 vezes espera 10 minutos.',
      'Placas de vídeo mais antigas: o ArcaCast testa o encoder antes de entrar ao vivo e, se ele não aguentar, troca sozinho para um modo compatível. O modo que funcionou fica salvo para as próximas vezes.',
      'A transmissão volta sozinha se o vídeo falhar no meio (por exemplo, quando o driver da placa reinicia).',
      'Quem assiste não vê mais a tela ficar preta por causa de um erro de decodificação.',
      'Ajustes ganhou "Copiar diagnóstico" e "Abrir pasta de logs" para ajudar quando algo não funcionar.',
      'Novidades e a versão do app agora aparecem no canto inferior esquerdo da tela inicial.',
    ],
  },
  {
    version: '1.0.0',
    date: '28/11/2026',
    items: [
      'Primeira versão publicada no GitHub, com atualização automática (nunca no meio de uma sala).',
      'Transmita a tela, uma janela ou a webcam, com até 2 transmissões ao mesmo tempo na sala.',
      'Cada tela pode ir para uma janela separada e ser levada a outro monitor.',
      'Pedidos de amizade: adicione pelo código e a outra pessoa aceita.',
      'Áudio por aplicativo, mesmo dos apps que ainda não estão tocando nada.',
    ],
  },
];
