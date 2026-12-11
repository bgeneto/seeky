# Documentação do utilizador do Seeky

O Seeky é um motor de pesquisa local para os ficheiros do seu computador. Indexa
as pastas que escolher e encontra ficheiros pelo nome, por palavras e — quando o
modelo semântico local está disponível — pelo significado. Os resultados mostram
os trechos correspondentes com os termos realçados e abrem o ficheiro na
aplicação habitual.

O Seeky é **apenas pesquisa**: não tem chat, respostas ou resumos gerados, conta,
chave de licença nem telemetria. Nada do que indexa, pesquisa ou pré-visualiza é
enviado para fora.

## Começar por aqui

| Quero… | Ler |
|---|---|
| Iniciar o Seeky, adicionar uma pasta e pesquisar | [Primeiros passos](getting-started.md) |
| Compilar e instalar o Seeky no Windows | [Build and install on Windows](../build-and-install-windows.md) (em inglês) |
| Saber o que fica no meu computador e o que usa a rede | [Privacidade](privacy.md) |
| Resolver um erro ou um índice lento | [Resolução de problemas](troubleshooting.md) |

Versão em inglês: [English](../README.md). O guia de compilação e instalação
para Windows está disponível apenas em inglês.

## Estado atual

O repositório está na **candidata de lançamento 0.7.5**; a **0.7.4** é a última
versão publicada, disponível para Windows 10/11 x64 e Linux x86_64. Alguns
fluxos descritos aqui fazem parte do produto aprovado mas ainda não existem na
compilação atual. Todas as páginas os assinalam como **previsto**, em vez de os
descrever como funcionalidades disponíveis.

| Área | Compilação atual (0.7.4 publicada; 0.7.5 candidata) | Objetivo 1.0 |
|---|---|---|
| Instalação | Instaladores não assinados para Windows x64 (MSI, NSIS) e Linux x86_64 (AppImage, `.deb`, `.rpm`) | Instaladores assinados para Windows e Linux; o macOS não faz parte do lançamento atual |
| Pesquisa | Nome, palavras (BM25) e significado quando há um modelo local configurado | Resultados progressivos Instant → Hybrid → Refined |
| Modelos | Lidos de caminhos locais explícitos, nunca descobertos noutra instalação | Transferência verificada em segundo plano no primeiro arranque, reparação, pacote offline |
| OCR para PDF digitalizado e imagens | Indisponível | Pacote de recursos opcional para CPU |
| Pesquisa de imagens | Indisponível | Pacote visual opcional |

## Escolher uma GPU

Quando o pacote WebGPU instalado oferece pelo menos dois adaptadores nomeados
selecionáveis, **Configurações > Preferências > Desempenho** mostra **GPU** no
Windows e no Linux. **Automática** é a predefinição. Escolher um dispositivo
guarda a escolha e pede para sair e reabrir o Seeky; a linha mostra o
dispositivo em uso. No Windows o Seeky verifica o LUID; no Linux verifica os
UUIDs do dispositivo e do driver Vulkan. Se o dispositivo guardado já não
existir, reponha **Automática**; a pesquisa continua na CPU. Uma escolha
guardada que já não é oferecida continua visível para reposição. O macOS
arm64 tem uma única GPU e não mostra a escolha, e o pacote WebGPU original
sem o seletor oferece apenas Automática.

O estado de engenharia de cada linha é acompanhado no
[plano de implementação](../../archive/plans/seeky-implementation-plan.md).

## Âmbito

O Seeky encontra ficheiros e mostra provas. Não resume, reescreve nem gera texto;
não se liga a serviços na nuvem, servidores MCP ou APIs externas; e não tem
painéis de métricas nem estatísticas de utilização. A definição do produto e os
princípios não negociáveis estão na [visão do produto](../../product/vision.md).

## Documentação do produto e técnica

- [Mapa da documentação](../../README.md) — o conjunto completo e a sua
  precedência.
- [Arquitetura](../../architecture/README.md) — indexação, recuperação,
  inferência, aprovisionamento.
- [Especificações](../../specs/README.md) — os contratos de comportamento
  aprovados, incluindo a
  [SPEC-0013 (aprovisionamento)](../../specs/SPEC-0013-provisioning-and-distribution.md)
  e a [SPEC-0014 (experiência de ambiente de trabalho)](../../specs/SPEC-0014-desktop-experience.md).
- [Benchmarks](../../benchmarks/README.md) — metodologia e relatórios
  registados. Qualquer valor de desempenho ou qualidade nestas páginas é citado
  de um deles.

## Convenções

- Estes documentos estão em português europeu. Os rótulos da interface são uma
  tradução separada e podem usar outra variante regional (por exemplo,
  «Configurações» em vez de «Definições»); os nomes de ecrãs e controlos são
  indicados como aparecem na interface em inglês.
- Os caminhos são escritos como `%APPDATA%`, `%LOCALAPPDATA%` ou `<repo>`, nunca
  como um caminho pessoal.
- «Hoje» significa a compilação atual; «previsto» significa concebido e
  especificado, mas ainda não distribuído. O comportamento previsto aponta para a
  especificação ou o pacote de trabalho correspondente.

## Comunicar um problema

Use o sistema de issues do repositório. Indique a mensagem exata que a aplicação
mostra, a versão do Seeky e a versão do Windows. Não anexe documentos, caminhos
completos de pastas nem nada que não publicaria; o Seeky nunca os envia por si
(ver [Privacidade](privacy.md)).
