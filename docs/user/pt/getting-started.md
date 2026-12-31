# Primeiros passos

O Seeky pesquisa os seus próprios ficheiros. Cria um índice local das pastas que
escolher e encontra ficheiros e trechos pelo nome, por palavras e — quando o
modelo semântico local está disponível — pelo significado. Os resultados abrem na
pré-visualização do Seeky e o ficheiro abre na aplicação habitual. Tudo corre no
seu computador.

Esta página cobre: o que o Seeky faz, o primeiro arranque atual, os formatos
suportados, como ler os resultados e o que ainda está previsto.

## O que o Seeky faz

- Indexa as pastas que adicionar, incluindo alterações feitas enquanto está a
  correr.
- Encontra ficheiros pelo nome e caminho, por palavras e frases, e pelo
  significado.
- Mostra o trecho correspondente com os termos realçados, a pasta, o tipo de
  ficheiro e a página quando é conhecida.
- Abre o ficheiro na aplicação predefinida do sistema.
- Corre no CPU. Uma GPU nunca é necessária e uma NPU é opcional.

O Seeky não é um chatbot, não responde a perguntas e não resume nem gera texto.
É um motor de pesquisa.

## Estado atual (candidata 0.8.1)

O Seeky é compilado e executado a partir do repositório, e a 1.0 distribui
instaladores não assinados.

- **Os instaladores não são assinados.** A 1.0 não tem certificado Windows nem
  chave de assinatura Linux, por isso o sistema mostra o aviso de publicador
  desconhecido; as notas de lançamento dizem que o artefacto não está assinado.
- **Sistemas suportados:** Windows 10 1809 ou mais recente (x64) e Ubuntu 24.04
  ou mais recente (x64). O macOS não faz parte do lançamento atual. Windows
  ARM64 e Ubuntu 22.04 não são suportados na 1.0.
- **Ainda não existe ecrã de aprovisionamento.** A compilação atual espera que o
  modelo de inferência, o ONNX Runtime e o PDFium sejam fornecidos localmente:
  o PDFium obtido e colocado no lugar com
  [`tools/seeky-pdfium`](../../../tools/seeky-pdfium/README.md), e o modelo e o
  runtime a partir dos caminhos explícitos documentados em
  [`apps/desktop/README.md`](../../../apps/desktop/README.md). O Seeky lê
  exatamente esses locais e nunca os vai buscar à instalação de outra aplicação.
  Esta dependência é temporária; o pacote de trabalho de aprovisionamento
  (WP-6.8) remove-a.

### Compilar e executar a partir do código-fonte

Pré-requisitos (Windows): Node.js 20+, Rust stable com a toolchain MSVC, Visual
Studio Build Tools, WebView2 e Git LFS. Os caminhos exatos do modelo e do runtime
estão em [`apps/desktop/README.md`](../../../apps/desktop/README.md).

```powershell
git lfs install
cd apps\desktop
npm install
npm run tauri dev
```

Para um binário de produção, siga os comandos de compilação do mesmo documento.

## Primeiro arranque

1. **Inicie o Seeky.** A janela abre em **Search**.
2. **Adicione uma pasta.** Escolha **Add folder** no ecrã de pesquisa ou em
   **Local Files** e selecione uma pasta. O Seeky começa logo a vigiá-la. Para um
   teste rápido, use `apps\desktop\demo` no repositório.
3. **Indexe a pasta.** Uma pasta nova é vigiada mas não é pesquisável até ser
   indexada. Clique em **Index** junto à pasta, ou use **Reindex** para a
   reconstruir.
4. **Pesquise imediatamente.** A pesquisa por nome e por palavras funciona antes
   de qualquer modelo estar carregado. É intencional: o Seeky é lexical-first,
   pelo que uma primeira pesquisa nunca espera por uma transferência de modelo
   nem por embeddings
   ([ADR-0018](../../adr/0018-lexical-first-availability.md)).
5. **Encontre pelo significado quando o modelo estiver ativo.** Com o modelo de
   embeddings local configurado e carregado, os resultados incluem também
   correspondências semânticas. O cabeçalho dos resultados indica
   `hybrid BM25 + embeddings`; sem modelo, indica `BM25 only`.

### O que o aprovisionamento vai acrescentar

O primeiro arranque da versão 1.0 mantém a ordem lexical-first e acrescenta uma
transferência em segundo plano:

1. O instalador pequeno fornece a aplicação e as peças de extração de que a
   pesquisa lexical precisa, incluindo o PDFium.
2. O Seeky obtém um manifesto de recursos assinado e transfere o runtime de
   inferência, o modelo de embeddings e o reranker. Cada ficheiro é verificado
   por assinatura e SHA-256 antes de ser usado.
3. Os recursos são instalados numa cache versionada e reutilizados offline.
4. A pesquisa semântica ativa-se à medida que os recursos são verificados e a
   cobertura de embeddings cresce em segundo plano; a interface nunca fica
   bloqueada pela transferência.
5. A reparação volta a verificar e a transferir recursos em falta ou corrompidos.
   É possível importar um pacote offline numa máquina sem rede.

Objetivos: instalador ≤ 200 MB e transferência inicial predefinida ≤ 350 MB
([metodologia](../../benchmarks/methodology.md), limites D1 e D2; o D1 foi medido
a 2026-11-30 — o AppImage é o maior artefacto, com 89 856 504 B — e nenhum
conjunto de recursos medido cumpre ainda o D2). O
contrato completo está na
[SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) e na
[arquitetura de distribuição](../../architecture/distribution-and-provisioning.md).

## Formatos suportados

O Seeky indexa documentos cuja extensão conhece. Um ficheiro com qualquer outra
extensão nunca é colocado na fila, e o conteúdo binário não é interpretado como
texto.

| Formato | Extensões | O que o Seeky indexa |
|---|---|---|
| PDF | `pdf` | Camada de texto e números de página. As páginas digitalizadas são lidas com OCR. |
| Word | `docx` | Parágrafos |
| Excel / OpenDocument Calc | `xlsx`, `xls`, `ods` | Células das folhas |
| PowerPoint / OpenDocument Impress | `pptx`, `odp` | Texto e notas dos diapositivos |
| HTML | `html`, `htm`, `xhtml`, `xhtm`, `xht`, `shtml`, `shtm` | Texto legível |
| Texto simples | `txt`, `text`, `log` | Texto |
| Markdown | `md`, `markdown`, `mkd`, `mkdn`, `mdown`, `mdwn`, `mkdown`, `markdn`, `mdtxt`, `mdtext`, `mdx`, `rmd`, `qmd`, `livemd`, `rst`, `rest` | Texto |
| Marcação leve | `adoc`, `asciidoc`, `typ`, `tex`, `latex`, `ltx`, `bib`, `texi`, `texinfo`, `org`, `textile`, `wiki`, `mediawiki`, `creole`, `pod`, `rdoc`, `t2t`, `fountain`, `nfo` | Texto (com a marcação tal como está escrita) |
| Legendas, calendário, contactos | `srt`, `vtt`, `sbv`, `ass`, `ssa`, `ics`, `vcf` | Texto |
| Dados e marcação | `csv`, `tsv`, `json`, `json5`, `jsonc`, `jsonld`, `geojson`, `jsonl`, `ndjson`, `xml`, `rss`, `atom`, `opml`, `xlf`, `xliff`, `dita`, `ditamap`, `dbk`, `fb2`, `yaml`, `yml`, `toml` | Texto |
| Código-fonte | extensões de código comuns (por exemplo `rs`, `py`, `ts`, `go`, `java`) | Texto |

Notas:

- **A extração de PDF precisa do PDFium**, uma biblioteca nativa. Sem ela, os PDF
  não são indexados pelo conteúdo; ver
  [Resolução de problemas](troubleshooting.md).
- **PDF digitalizados e imagens** são lidos com OCR no seu computador
  ([SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md)). O pacote de OCR faz
  parte da primeira transferência. Em **Configurações › Indexação**,
  **Reconhecer texto em PDFs digitalizados (OCR)** vem ligado e **Indexar texto
  em imagens (OCR)** vem desligado.
- **O Seeky atualiza sozinho o pacote de OCR que usa.** Quando uma atualização do
  Seeky traz um pacote mais novo e o OCR está ligado, o Seeky transfere-o depois
  de arrancar, ou quando liga o OCR. Com o OCR desligado, não o faz. Transfere
  apenas este pacote, alguns megabytes, da página de lançamentos do Seeky no
  GitHub, e não envia nada sobre si nem sobre os seus ficheiros. O pacote antigo
  continua a funcionar até o novo provar que lê uma página, e mantém-se se algo
  falhar. **Configurações › Pacotes opcionais** mostra o estado da atualização e
  tem um botão **Atualizar agora**.
- **Código-fonte** é opcional no desenho do produto, desligado por predefinição
  ([ADR-0024](../../adr/0024-source-code-indexing-opt-in.md)); o controlo nas
  definições está previsto e, até existir, a compilação atual indexa os ficheiros
  de código que encontrar nas suas pastas.
- **Não suportado:** `.doc` binário antigo, áudio, vídeo e ficheiros compactados
  como `.zip`. A lista de extensões com autoridade é o
  [Apêndice A da SPEC-0008](../../specs/SPEC-0008-document-extraction.md#appendix-a---file-classes-normative).

## Pesquisar e ler os resultados

Escreva uma palavra, uma frase, um identificador ou uma descrição em linguagem
natural no campo de pesquisa. Os resultados atualizam-se à medida que escreve.

Cada resultado mostra:

| Parte | Significado |
|---|---|
| Título | O nome do ficheiro, com os caracteres correspondentes realçados |
| Pontuação | Uma pontuação de relevância apenas para esta consulta; quanto maior, melhor |
| Linha de caminho | A pasta que contém o ficheiro, a extensão e a página quando o extrator a registou |
| Trecho | O trecho correspondente, com os termos da consulta realçados |
| Etiquetas | Que recuperadores corresponderam: `filename`, `BM25` ou `semantic` |

O cabeçalho acima da lista mostra o número de resultados e o tempo da pesquisa,
além do modo ativo (`hybrid BM25 + embeddings` ou `BM25 only`) e do backend.

Clique num resultado para abrir a **pré-visualização**, que mostra o texto
extraído à volta da correspondência com realces. **Open file** abre o ficheiro na
aplicação predefinida; código-fonte e tipos desconhecidos são mostrados na pasta,
porque o Seeky só abre diretamente formatos de documento conhecidos.

Como ler a lista:

- **As pontuações ordenam resultados dentro de uma consulta.** Não são
  comparáveis entre consultas, entre fases ou entre resultados de texto e de
  imagem; não as use como medida de qualidade.
- **As etiquetas descrevem provas, não certeza.** Uma correspondência `semantic`
  significa que o trecho está próximo em significado e pode não conter nenhuma
  das suas palavras. Uma correspondência `filename` significa que o nome ou o
  caminho correspondeu e o trecho pode ser mostrado apenas como contexto.
- **Uma lista só com BM25** significa que a fase semântica não está ativa, não
  que não exista nenhuma correspondência semântica.

A entrega progressiva — primeiro nome/palavras, depois híbrida, depois
reranking — faz parte do desenho aprovado (WP-7.3) e não existe na compilação
atual, que devolve uma resposta por consulta.

## Manter o índice atualizado

- **Vigilância em tempo real.** O Seeky vigia cada pasta ativa e aplica alterações
  após um pequeno atraso. Criação, edição, renomeação e eliminação são tratadas.
- **Duas velocidades.** A velocidade padrão da indexação gasta pouca energia e
  deixa o computador livre para si; corre nos núcleos eficientes do processador,
  quando ele os tem. **Velocidade máxima**, em **Arquivos locais**, usa todos os
  núcleos, e a placa gráfica quando está instalada para o Seeky e é mais rápida.
  A velocidade máxima termina sozinha quando o índice fica em dia.
- **Pausar e retomar.** Cada pasta tem um interruptor de vigilância. Pausar
  interrompe as atualizações automáticas; a pasta continua pesquisável com o que
  já está indexado.
- **Reindexar.** Use **Reindex** para apanhar edições feitas com o Seeky fechado,
  ou para tentar de novo uma pasta após erros de extração. Ficheiros inalterados
  são ignorados por tamanho e data de modificação; uma reindexação completa também
  remove entradas de ficheiros que já não existem.
- **Saúde do índice.** O painel em **Local Files** mostra se a vigilância está
  ativa, alterações pendentes, a última indexação, ficheiros ignorados e erros, e
  problemas de extração. **Cancel indexing** interrompe depois do ficheiro
  atual; o detalhe por motivo está em **Configurações › Diagnósticos › Índice**.

### Deixar ficheiros de fora

O Seeky não indexa o que deixar de fora nem reage a alterações nesses locais. Os
seus ficheiros no disco nunca são alterados.

- **Uma subpasta.** Em **Arquivos locais**, abra **Subpastas ignoradas** numa
  pasta e escolha **Ignorar uma subpasta…**.
- **Ficheiros e pastas pelo nome.** Em **Configurações › Indexação**, escreva um
  padrão por linha em **Ignorar por nome** e escolha **Salvar lista**. A lista vale para
  todas as suas pastas.

| Padrão | Deixa de fora |
|---|---|
| `backup/` ou `*/backup/*` | Todas as pastas chamadas `backup`, com tudo o que têm dentro |
| `*draft*` | Todos os ficheiros e pastas cujo nome contém `draft` |
| `*.log.txt` | Todos os ficheiros e pastas cujo nome termina em `.log.txt` |
| `/Photos/2019/` | Só a `Photos/2019` que está diretamente dentro de uma pasta adicionada |

`*` vale por quaisquer caracteres dentro de um nome, e `?` por exatamente um.
Maiúsculas e minúsculas são iguais. Se houver ficheiros indexados que sairiam do
índice, o Seeky diz primeiro quantos são e mostra alguns. Quando retira uma
entrada de uma lista, o Seeky volta a indexar os seus ficheiros.

Se adicionar uma unidade inteira, a pasta `Temp` ou `tmp` que está diretamente
nela fica de fora por si só. Para indexar uma pasta dessas, adicione-a como uma
pasta própria.

Renomear ou mover um ficheiro não altera o significado de um trecho, por isso uma
renomeação não deve voltar a gerar embeddings; o índice de nomes é atualizado em
separado. É uma invariante do desenho do pipeline de indexação
([arquitetura](../../architecture/indexing.md)).

## Definições

| Definição | Opções | Notas |
|---|---|---|
| Idioma | Predefinição do sistema, English, Português | Aplica-se de imediato; a predefinição segue o sistema |
| Tema | Predefinição do sistema, Claro, Escuro | Exatamente dois temas; a predefinição segue o sistema |
| Backend | Automático, CPU, WebGPU, NPU | O automático usa o CPU enquanto nenhum fornecedor for validado e medido como mais rápido. Nem o WebGPU nem a NPU são necessários |

Em **Configurações › Diagnósticos**, **Índice** e **Motor e caminhos** mostram o que está
carregado e onde foram encontrados o modelo, o runtime, o PDFium e a base de
dados. São o primeiro sítio a consultar quando a pesquisa semântica ou a extração
de PDF não estão disponíveis.

## Previsto, ainda fora da compilação atual

| Fluxo | Estado |
|---|---|
| Aprovisionamento em segundo plano, reparação, importação de pacote offline | WP-6.3 (a transferência e a verificação existem, WP-6.2) |
| Resultados progressivos e navegação por teclado | WP-7.3 |
| Cobertura por pasta e estado da indexação semântica | WP-7.4 |
| Filtros por pasta, tipo, data e tamanho ligados à recuperação | WP-7.5 |
| Controlo de indexação de código, diagnóstico avançado, avisos de terceiros | WP-7.6 |
| Reranking | Fase 4 |
| Pesquisa de imagens (pacote visual opcional) | Fase 10 |
| Instalador para Windows ARM64 | Não incluído na 1.0 |

## Relacionado

- [Privacidade](privacy.md) — o que fica local e o que usa a rede.
- [Resolução de problemas](troubleshooting.md) — diretório ocupado, recursos em
  falta, extração de PDF, primeiro índice lento.
- [Visão do produto](../../product/vision.md) — âmbito e princípios.
- [Plano de implementação](../../archive/plans/seeky-implementation-plan.md) — estado dos
  pacotes de trabalho.
