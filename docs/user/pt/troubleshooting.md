# Resolução de problemas

Cada entrada indica o sintoma, a causa provável e o que fazer. Se uma entrada não
ajudar, recolha a mensagem exata e o estado mostrado em **Local Files** e nas
definições e abra uma issue (ver o fim desta página). O Seeky nunca envia
documentos nem registos por si.

## «A indexação já está a correr para este diretório de dados»

**Causa.** O Seeky permite apenas um escritor por diretório de dados. Outra
janela, um processo antigo ou outra compilação está a usar o mesmo `seeky.db`.

**O que fazer.**

1. Feche todas as outras janelas do Seeky.
2. Verifique no Gestor de Tarefas se resta algum processo do Seeky e termine-o.
3. Volte a iniciar o Seeky e tente de novo. O bloqueio é libertado quando o
   processo proprietário termina, por isso uma falha não deixa o diretório
   permanentemente ocupado.

Uma mensagem semelhante aparece quando dois aprovisionamentos se sobrepõem: só é
permitido um aprovisionador por diretório de dados, e o segundo indica que está
ocupado e tem de esperar. Não elimine `seeky.db` com o Seeky em execução.

## O índice de busca está danificado

**Sintoma.** Ao iniciar, o Seeky mostra “O índice de busca está danificado.” e,
abaixo, “O Seeky não consegue abri-lo, mas seus arquivos não foram afetados.
Reconstrua o índice para voltar a usar o Seeky.” Os botões são **Reconstruir
índice…** e **Abrir pasta de registros**.

**Causa.** Partes do arquivo que guarda o índice não podem mais ser lidas como
foram gravadas. Um disco com defeito, uma queda de energia ou outro programa que
alterou o arquivo podem causar isso. Seus arquivos não são alterados. O índice é
feito a partir deles, por isso pode ser feito de novo.

O Seeky não vigia o índice enquanto está parado. O dano aparece quando o Seeky
abre o índice, ou na única verificação que ele faz depois de não ter sido fechado
normalmente. Se essa verificação encontrar um dano, **Arquivos locais** mostra
“O índice de busca está danificado, por isso a indexação parou. Seus arquivos não
foram afetados, e a busca pode continuar funcionando até você fechar o Seeky.
Feche o Seeky e abra-o de novo. Se o índice não abrir, o Seeky oferece a
reconstrução.” Para fechar o Seeky, escolha **Sair** no menu da bandeja. Fechar a
janela não basta.

### O que o botão faz

**Reconstruir índice…** abre a pergunta “Reconstruir o índice de busca?”. O Seeky
não exclui nada até você escolher **Excluir e reconstruir**. **Cancelar** ou a
tecla Esc fecha a pergunta. O Seeky nunca reconstrói sozinho.

A pergunta diz: “O Seeky exclui o índice danificado e o seu histórico de busca.
Depois, suas pastas precisam ser indexadas de novo. Com muitos arquivos, isso
pode levar horas; a busca por palavras-chave volta primeiro. Seus arquivos no
disco não são alterados. Suas configurações e estas pastas são mantidas:”. Em
seguida vem a lista das suas pastas.

Depois que você confirma, o Seeky primeiro tenta abrir o índice mais uma vez. Se
conseguir, usa o índice como está e não exclui nada. Se não conseguir, põe um
índice novo no lugar do danificado e abre. Enquanto isso, mostra “Reconstruindo o
índice…”. Se o Seeky parar no meio, por exemplo numa queda de energia, a próxima
abertura tem o índice antigo ou o novo, nunca uma mistura.

| O quê | Depois da reconstrução |
|---|---|
| Seus arquivos no disco | Não são alterados |
| Suas pastas, se cada uma é monitorada e as subpastas ignoradas | Ficam |
| Suas configurações, como **Ignorar por nome**, OCR e a opção do histórico | Ficam |
| Modelos baixados, resultados do teste de velocidade, atalho, início com o sistema, tema, idioma, registros | Ficam |
| Histórico de busca | Excluído |
| O índice e o texto lido dos seus arquivos, também por OCR | Excluídos e depois feitos de novo a partir dos arquivos |

Depois o Seeky indexa suas pastas de novo. Com muitos arquivos, isso pode levar
horas. A busca por palavras-chave volta primeiro; a busca por significado é a que
mais demora. A indexação começa sozinha. Se você a tinha pausado, retome-a em
**Arquivos locais**.

### Se as pastas não puderem ser lidas

Nesse caso a pergunta tem outro texto: “O Seeky exclui o índice danificado e o
seu histórico de busca. Ele não consegue ler a lista das suas pastas nem suas
configurações. Depois, adicione suas pastas de novo e confira suas configurações,
inclusive o que o Seeky deve ignorar. Seus arquivos no disco não são alterados.”

Aqui não são mantidas nem as pastas nem as configurações. Depois da reconstrução:

1. Confira as **Configurações**. As configurações de indexação, busca e
   desempenho voltam ao padrão. Preencha **Ignorar por nome**, em
   **Configurações › Indexação**, antes de adicionar pastas.
2. Adicione suas pastas de novo em **Arquivos locais**.
3. Defina de novo as **Subpastas ignoradas** de cada pasta.

Até você fazer isso, o Seeky pode indexar arquivos que antes você tinha deixado
de fora.

A pergunta também pode abrir uma segunda vez, com este texto, depois que você
confirmou a primeira. Isso quer dizer que as pastas não puderam mais ser lidas.
Nada foi excluído.

### Se a reconstrução não acontecer

| O Seeky mostra | O que fazer |
|---|---|
| “Outro programa está usando o índice. Feche esse programa e tente de novo.” | Feche outro programa que possa estar com o arquivo aberto, como um programa de backup, um antivírus em varredura, um visualizador de banco de dados ou um segundo Seeky. Depois escolha **Reconstruir índice…** de novo |
| “O disco está cheio. Nada foi excluído. Libere espaço e tente de novo.” | Libere espaço no disco que guarda os dados do Seeky e tente de novo |
| “O Seeky não conseguiu reconstruir o índice. Os detalhes estão no registro local.” | Escolha **Sair** no menu da bandeja, abra o Seeky e tente de novo. Se falhar outra vez, use **Abrir pasta de registros** e [comunique o problema](#comunicar-um-problema) |

Se a tela mostrar “O Seeky não conseguiu abrir o índice de busca.”, é outro caso,
e não há botão para reconstruir. Siga o texto dessa tela e não apague nenhum
arquivo.

### Se acontecer de novo

Verifique se o disco tem erros com as ferramentas do seu sistema. Um disco com
defeito também pode danificar o índice novo.

### Guardar uma cópia do arquivo danificado

Isto é opcional. A reconstrução exclui o arquivo danificado, e o Seeky não guarda
cópia. Se você quiser uma, faça antes de confirmar:

1. Escolha **Sair** no menu da bandeja.
2. Abra a pasta de dados: `%APPDATA%\ai.seeky.desktop` no Windows,
   `~/.local/share/ai.seeky.desktop` no Linux.
3. Copie `seeky.db`, e todos os outros arquivos dali cujo nome começa com
   `seeky.db`, para uma pasta fora da pasta de dados.
4. Abra o Seeky de novo e escolha **Reconstruir índice…**.

A cópia tem texto dos seus documentos e o seu histórico de busca, e pode ser
grande. Guarde-a só para você, não a anexe a uma issue e apague-a quando não
precisar mais.

## A pesquisa semântica não está disponível ou os resultados dizem «BM25 only»

**Sintoma.** Os resultados mostram a etiqueta `BM25 only`, nenhum resultado tem a
etiqueta `semantic`, ou **Configurações › Diagnósticos › Motor e caminhos** não
mostra nenhum motor carregado.

**Causa.** O modelo de embeddings e o ONNX Runtime não estão configurados ou não
carregaram. Na compilação atual são lidos dos caminhos explícitos documentados em
[`apps/desktop/README.md`](../../../apps/desktop/README.md), e ainda não existe
ecrã de aprovisionamento. Motivos possíveis:

- o diretório do modelo ou a biblioteca do runtime está em falta ou tem a versão
  errada;
- o modelo falhou o carregamento ou a verificação de paridade;
- o backend escolhido não existe nesta máquina.

**O que fazer.**

1. Abra **Configurações › Diagnósticos › Motor e caminhos** e leia **Motor ativo** e
   **Caminhos dos modelos**. Uma entrada `-` ou «not found» identifica a peça em falta.
2. A pesquisa por nome e por palavras continua a funcionar; a fase semântica é um
   acrescento, não uma substituição.
3. Numa compilação de desenvolvimento, aponte o Seeky para os recursos com os
   caminhos e as variáveis de ambiente descritos em
   [`apps/desktop/README.md`](../../../apps/desktop/README.md)
   (`SEEKY_MODEL_DIR` e `SEEKY_ORT_LIB` para o motor; esse documento lista as
   variantes da prova de conceito).
4. Quando o aprovisionamento existir (WP-6.3), **Repair assets** volta a calcular
   os hashes do conjunto ativo e transfere o que estiver em falta ou corrompido,
   e uma atualização falhada mantém o conjunto verificado anterior utilizável.
5. Nunca aponte o Seeky para um índice criado com outro modelo de embeddings ou
   outra dimensão. Vetores de espaços de modelo diferentes nunca são comparados;
   se o modelo mudar, o Seeky tem de reconstruir o índice semântico em vez de
   misturar espaços.

## Os PDF não são pesquisáveis

**Sintoma.** Os PDF aparecem pelo nome mas o conteúdo nunca corresponde a uma
consulta; o painel de saúde lista problemas de extração ou ficheiros ignorados.

**Causa.** A extração de texto de PDF precisa do PDFium, uma biblioteca nativa.
Sem ela, um PDF não pode ser lido pelo conteúdo.

**O que fazer.**

1. Confirme que o PDFium é encontrado: **PDFium**, em **Configurações ›
   Diagnósticos › Motor e caminhos**, deve mostrar um caminho, não `-`.
2. O instalador previsto inclui o PDFium como dependência de nível 0, porque a
   pesquisa lexical em PDF tem de funcionar antes de qualquer transferência de
   modelo ([ADR-0018](../../adr/0018-lexical-first-availability.md)). Na
   compilação atual, obtenha-o com
   [`tools/seeky-pdfium`](../../../tools/seeky-pdfium/README.md), que coloca a
   biblioteca na pasta `resources/pdfium/` da aplicação. Uma compilação de
   depuração pode ainda indicar uma cópia com `SEEKY_PDFIUM_DLL`.
3. Reinicie o Seeky e use **Reindex** na pasta. Os ficheiros que falharam são
   tentados de novo; os ficheiros não-PDF inalterados são ignorados.
4. Os outros formatos não são afetados, e os PDF continuam a ser encontrados pelo
   nome e pelo caminho enquanto o texto não estiver disponível.
5. Um PDF só com imagens digitalizadas continua sem camada de texto mesmo depois
   de o PDFium funcionar. O OCR lê essas páginas
   ([SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md)): confirme que a primeira
   transferência terminou e que **Reconhecer texto em PDFs digitalizados (OCR)**
   está ligado em **Configurações › Indexação**.

## A primeira indexação é lenta

**Causa.** A indexação tem duas velocidades. Nomes e palavras são indexados
primeiro, pelo que os ficheiros ficam localizáveis em segundos. O significado é
calculado em segundo plano e custa muito mais num CPU, sobretudo numa pasta
grande.

**O que esperar.**

- Os resultados por nome e por palavras aparecem antes de a cobertura semântica
  estar completa.
- A cobertura semântica cresce enquanto o Seeky está a correr; os resultados vão
  ganhando correspondências `semantic` à medida que os trechos são processados.
- A pesquisa interativa tem sempre prioridade sobre a geração de embeddings em
  segundo plano, por isso pesquisar durante uma primeira indexação é mais lento
  do que pesquisar um índice em repouso, mas não espera que a indexação termine.
- Pastas grandes demoram mais do que pastas pequenas. Não existe uma promessa de
  tempo fixa; os limites e as medições estão na
  [metodologia de benchmarks](../../benchmarks/methodology.md) e nos respetivos
  relatórios.

**O que ajuda.**

- Escolha **Velocidade máxima** em **Arquivos locais**. A velocidade padrão é
  lenta de propósito, para poupar energia e deixar o computador livre para si.
- Indexe primeiro uma subpasta mais pequena e adicione a pasta principal depois.
- Deixe o Seeky a correr enquanto preenche a cobertura semântica; fechá-lo
  interrompe o trabalho em segundo plano.
- Use **Cancel** se precisar da máquina agora; o ficheiro atual termina primeiro.
- Use **Reindex** mais tarde em vez de eliminar e reconstruir: os ficheiros
  inalterados são ignorados por tamanho e data de modificação, e uma reindexação
  completa remove entradas de ficheiros que já não existem.

## Alguns ficheiros foram ignorados

O painel **Index health** indica uma contagem de ignorados/erros. O detalhe por
motivo está em **Configurações › Diagnósticos › Índice**. Motivos comuns:

| Motivo | O que fazer |
|---|---|
| Extensão não suportada | Consulte a lista em [Primeiros passos](getting-started.md); renomeie ou converta se o conteúdo for importante |
| Conteúdo binário ou não textual | Nada a fazer; o ficheiro não é um documento que o Seeky consiga ler |
| Ficheiro corrompido ou encriptado | Repare ou desencripte fora do Seeky e use **Reindex** |
| Ficheiro demasiado grande para o limite configurado | Divida-o ou [deixe-o de fora](getting-started.md#deixar-ficheiros-de-fora) |
| Permissão negada | Conceda acesso de leitura e use **Reindex** |
| Ficheiro desapareceu durante a indexação | Normal para ficheiros movidos ou eliminados a meio; a entrada é descartada |

Um ficheiro ignorado mantém a versão indexada anterior quando existe, pelo que
um erro não apaga silenciosamente uma entrada válida.

## Falta um ficheiro no índice

Veja **Subpastas ignoradas** da pasta dele em **Arquivos locais** e **Ignorar por
nome** em **Configurações › Indexação**. A pasta `Temp` ou `tmp` que está diretamente numa
unidade também fica de fora quando a pasta adicionada é a unidade inteira.

Se o Seeky disser que não foi possível ler uma destas listas, mantém o que já está
indexado e não acrescenta nada de novo onde a lista vale. Escolha **Começar uma
nova lista**, ou salve de novo a lista em **Configurações › Indexação**.

## Uma pasta foi adicionada mas não está a ser vigiada

**Sintoma.** A pasta aparece na lista mas **Index health** indica que a vigilância
falhou, ou as alterações não são detetadas.

**Causa.** A pasta pode estar indisponível (removida, desconectada ou numa unidade
de rede) ou o sistema recusou a vigilância da pasta.

**O que fazer.**

1. Confirme que a pasta existe e que consegue lê-la.
2. As unidades de rede e os índices em unidades removíveis estão adiados no
   desenho do produto e ainda não são suportados. Indexe uma pasta local.
3. Use **Reindex** para atualizar a pasta manualmente; o aviso mostrado ao
   adicionar uma pasta também o sugere.
4. Se a pasta foi removida e recriada, remova-a do Seeky, adicione-a de novo e
   indexe-a.

## Um backend escolhido não está disponível

**Sintoma.** Escolher WebGPU ou NPU devolve um erro ou «indisponível».

**Causa.** A máquina não tem o hardware, o controlador ou o runtime desse backend,
ou o pacote opcional WebGPU não está instalado.

**O que fazer.** Escolha **Automático** ou **CPU**. O modo automático usa o CPU
por desenho; a aceleração por NPU ou GPU é opcional e nunca necessária. No Linux,
o WebGPU também precisa do carregador Vulkan do sistema (`libvulkan.so.1`). Mudar de
backend não volta a gerar embeddings do índice, mas os vetores produzidos em
backends diferentes têm de vir do mesmo espaço de modelo. Se mudar o modelo e não
o backend, conte com uma reconstrução semântica.

## A barra de estado diz «Usando a CPU»

**Sintoma.** A barra de estado mostra «Usando a CPU · reinicie o Seeky para voltar à
GPU».

**Causa.** O Seeky continua a trabalhar, mas no CPU. Pare o ponteiro sobre o aviso
para ver o motivo: a GPU deixou de funcionar, foi mais lenta do que o CPU enquanto o
Seeky indexava, ou outros programas, como um jogo ou um modelo de IA, usam quase toda
a memória dela.

**O que fazer.** Não é preciso fazer nada: a pesquisa e a indexação continuam. Para
voltar a usar a GPU, feche o programa que a ocupa e reinicie o Seeky (fechar a janela
deixa o Seeky na bandeja, por isso escolha **Sair** aí), ou corra **Testar velocidade
(CPU vs GPU)** em **Configurações › Desempenho**, que o aviso abre. Se a GPU é sempre
mais lenta no seu computador, escolha aí **Automático** ou **CPU** como backend, e o
aviso desaparece.

## O disco está cheio

Liberte espaço antes de tentar de novo. O aprovisionamento compara o espaço
necessário com o disponível antes de instalar e para antes de uma instalação
parcial ([SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md)).
Quando uma escrita falha por falta de espaço, a indexação pausa, **Arquivos
locais** avisa, e a pesquisa continua a servir o que já está indexado. Liberte algum
espaço e espere: em meio minuto o Seeky continua sozinho e volta a olhar as suas
pastas para ver o que mudou entretanto.

## Onde o Seeky guarda os dados e como reiniciar

- Diretório de dados: `%APPDATA%\ai.seeky.desktop` no Windows.
- Índice: `seeky.db` nesse diretório.
- Cache de recursos (quando o aprovisionamento existir): `assets\` no mesmo
  diretório.

Para reiniciar, feche primeiro o Seeky e elimine o diretório. O arranque seguinte
não tem índice nem pastas; adicione-as e indexe-as de novo. Remover uma única
pasta em **Local Files** elimina apenas os documentos indexados dessa pasta. Ver
[Privacidade](privacy.md) para a lista completa.

Se o Seeky disser que o índice de busca está danificado, não apague o
diretório: veja [O índice de busca está danificado](#o-índice-de-busca-está-danificado).

## Comunicar um problema

Abra uma issue no sistema de issues do repositório. Inclua:

- a versão do Seeky (a partir do instalador ou das propriedades do ficheiro da
  aplicação, enquanto não existir um ecrã «Acerca de»);
- a versão do Windows e, se for relevante, o backend escolhido;
- o que fez, por ordem;
- a mensagem exata da aplicação e as contagens mostradas em **Index health**.

Não anexe documentos, listagens de pastas, caminhos locais completos nem um
registo não tratado. Não há telemetria para desativar e nada é enviado
automaticamente.

## Relacionado

- [Primeiros passos](getting-started.md) — o fluxo normal.
- [Privacidade](privacy.md) — o que fica local.
- [Arquitetura de indexação](../../architecture/indexing.md) — indexação em duas
  velocidades e semântica de falhas.
