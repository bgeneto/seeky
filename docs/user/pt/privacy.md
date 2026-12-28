# Privacidade

O Seeky foi construído para que os seus documentos fiquem no seu computador. A
indexação, a pesquisa, a inferência e a pré-visualização são locais. Não há
conta, telemetria nem envio de relatórios de falhas. Esta página explica
exatamente o que fica local, o que pode usar a rede e como remover o que o Seeky
guarda.

Os princípios por trás desta página são o P3 (local-first) da
[visão do produto](../../product/vision.md) e o
[ADR-0010](../../adr/0010-no-account-no-license-key.md); o contrato de
aprovisionamento é a
[SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md).

## O que fica no seu computador

- **Conteúdo dos ficheiros, texto extraído e trechos.** Lidos apenas das pastas
  que adicionar.
- **O índice.** Metadados dos ficheiros, trechos, estatísticas de palavras e
  (quando o modelo semântico está ativo) vetores de embeddings, numa única base
  de dados SQLite.
- **Consultas e resultados.** Usados para responder à consulta; não são enviados
  para lado nenhum.
- **Pré-visualizações e trechos realçados.** Gerados localmente a partir do texto
  extraído.
- **Modelos e runtimes.** Usados localmente pelo ONNX Runtime.

No Windows, a compilação atual guarda os dados em
`%APPDATA%\ai.seeky.desktop` — `seeky.db` para o índice, mais caches locais. A
escolha de outro diretório de dados ainda não está exposta na interface.

## O que pode usar a rede

Apenas o **aprovisionamento de recursos**: obter o manifesto assinado e os
ficheiros públicos de modelos, runtimes e pacotes opcionais de que o Seeky
precisa. Funciona assim:

- A transferência é um pedido HTTPS só de leitura ao repositório público de
  recursos `seeky`. Não há credenciais de cliente, tokens nem contas.
- Os pedidos contêm apenas chaves de recursos do manifesto. Não transportam
  **conteúdo de documentos, nomes de ficheiros, caminhos de pastas, consultas nem
  dados identificativos**. A
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) verifica-o
  com tráfego capturado; é um limite de lançamento.
- Cada ficheiro é comparado com o seu hash SHA-256 e o manifesto com uma
  assinatura compilada na aplicação, antes de ser usado.
- Depois do aprovisionamento, o Seeky funciona totalmente offline. É possível
  importar um pacote offline numa máquina sem rede.
- Não se assume uma atualização automática da aplicação: a arquitetura mantém as
  atualizações orientadas por manifesto e exclui uma auto-atualização silenciosa
  do binário, a menos que uma decisão posterior acrescente um atualizador
  assinado.

**A atualização do pacote de OCR** é a única transferência que começa sem um
clique. Quando uma atualização do Seeky traz um pacote de reconhecimento de texto
mais novo e o OCR está ligado, o Seeky transfere esse pacote, alguns megabytes, da
página de lançamentos do Seeky no GitHub: depois de arrancar, ou quando liga o
OCR, e nunca com o OCR desligado. O pedido não leva nada sobre si nem sobre os
seus ficheiros. O pacote antigo continua a funcionar até o novo provar que lê uma
página.

O Seeky não tem outras funcionalidades de rede: sem sincronização na nuvem, sem
acesso à rede local, sem pesquisa remota, sem servidor de conectores ou API e sem
qualquer envio de conteúdo.

## O que o Seeky não faz

- Sem telemetria, análises, métricas de utilização ou relatórios de falhas.
- Sem conta, registo, ativação, subscrição ou chave de licença.
- Sem chat, resposta gerada, resumo, tradução ou legenda de imagens.
- Sem servidor MCP, API REST, CLI pública ou SDK de conectores.
- Sem revisão dos seus ficheiros por qualquer serviço remoto.

Os modelos generativos estão fora do âmbito por desenho. Um modelo
visão-linguagem só pode surgir como transcritor de OCR condicionado para páginas
digitalizadas, com um prompt fixo e uma verificação de alucinações, e apenas se
esse pacote estiver ativo
([ADR-0021](../../adr/0021-no-generative-models-in-product.md)).

## Registos e diagnóstico locais

Os registos e o diagnóstico do Seeky ficam na máquina. A regra do produto é que
os registos são locais e rotativos, não contêm texto de documentos e ocultam
caminhos por predefinição (com hash ou truncados). A superfície de diagnóstico
mostra estado técnico — backend ativo, modelo carregado, contagens do índice —
nunca conteúdo de documentos.

Se pedir ajuda, cole apenas a mensagem e o estado técnico. Não anexe documentos,
caminhos completos nem um registo não tratado; o Seeky não os envia por si.

## Acesso aos ficheiros

- O Seeky lê apenas as pastas que adicionar, sem os ficheiros e as subpastas que
  [deixar de fora](getting-started.md#deixar-ficheiros-de-fora).
- A interface não pode tocar no sistema de ficheiros diretamente: abrir um
  ficheiro e qualquer outra ação sobre ficheiros são comandos estreitos e
  explícitos do motor
  ([ADR-0006](../../adr/0006-narrow-webview-capabilities.md)).
- Abrir um documento usa a aplicação predefinida do sistema. Código-fonte e tipos
  desconhecidos são mostrados na pasta em vez de serem executados.
- Remover uma pasta remove também os seus documentos indexados do Seeky.

## Remover os seus dados

1. **Remova uma pasta** em **Local Files**. O Seeky elimina os documentos
   indexados dessa pasta e deixa de a vigiar. Os ficheiros no disco não são
   tocados.
2. **Reinicie tudo.** Feche o Seeky e elimine `%APPDATA%\ai.seeky.desktop`. Isto
   remove o índice e as caches locais; o arranque seguinte começa vazio.
3. **Desinstale.** Quando existirem instaladores assinados, desinstalar remove a
   aplicação. Verifique se o instalador também remove os dados em `%APPDATA%`; se
   não o fizer, elimine a pasta acima manualmente.

As ferramentas de cópia de segurança ou sincronização do sistema podem copiar o
diretório de dados do Seeky como qualquer outro dado de aplicação. O próprio
Seeky não copia conteúdo para outro local.

## Licenças e componentes de terceiros

O código-fonte do Seeky tem licença MIT. Os modelos, runtimes e bibliotecas
mantêm as suas próprias licenças permissivas, e cada recurso aprovisionado inclui
os respetivos ficheiros de licença e aviso. O registo do repositório está em
[`NOTICE.md`](../../../NOTICE.md); o limite de licenças permissivas é o
[ADR-0022](../../adr/0022-permissive-license-gate.md). Está prevista uma vista de
avisos de terceiros dentro da aplicação (WP-6.5).

## Relacionado

- [Primeiros passos](getting-started.md) — iniciar, indexar, pesquisar.
- [Resolução de problemas](troubleshooting.md) — erros e localização dos dados.
- [Arquitetura de distribuição e aprovisionamento](../../architecture/distribution-and-provisioning.md)
  — o contrato de recursos e de rede.
