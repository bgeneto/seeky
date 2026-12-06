UNIVERSIDADE ESTADUAL DO LESTE - PROGRAMA DE POS-GRADUACAO EM CIENCIA DA COMPUTACAO
TESE DE DOUTORADO
Autor: Rafael Monteiro   Orientadora: Profa. Dra. Beatriz Lacerda   Ano: 2025
Titulo: Protocolos de Consenso Tolerantes a Falhas Bizantinas em Redes de Borda com Baixa Potencia

1. Introducao
Sistemas embarcados distribuidos operam sob restricoes severas de energia, largura de banda e latencia intermitente. Esta pesquisa investiga algoritmos de replicacao de estado capazes de manter consistencia forte quando ate um terco dos nos apresenta comportamento arbitrario. Ao contrario de clusters em datacenters, nos de borda sofrem particoes frequentes e variacao termica.

2. Modelo de Sistema e Premissas
Assumimos uma rede parcialmente sincrona com N = 3f + 1 processos, onde f representa o limite superior de falhas simultaneas. Cada processo possui identificacao criptografica baseada em assinaturas Ed25519 e armazenamento persistente em memoria flash de baixa escrita. O relogio logico local avanca em rodadas de visao coordenadas por um lider rotativo.

3. Arquitetura do Protocolo Adaptativo
O protocolo reduz o numero de mensagens de O(N^2) para O(N) no caminho otimista por meio de agregacao de assinaturas por limiar. Quando um timeout de visao dispara, os nos executam uma troca de lider deterministica que preserva qualquer bloco ja preparado em quorum de 2f + 1 replicas. Um mecanismo de compactacao de log descarta entradas anteriores ao ultimo checkpoint estavel.

4. Metodologia de Injecao de Falhas
Para avaliar a resiliencia operacional, construimos um banco de testes com 16 placas ARM de baixo consumo conectadas por enlaces emulados com perda de pacotes entre 1% e 8%. Foram injetados tres cenarios de degradacao: queda abrupta do lider, atraso assimetrico de mensagens de preparo e envio de votos duplicados com assinaturas conflitantes. Em cada execucao coletamos latencia p50, p95 e p99 de confirmacao, alem do consumo energetico medio em watts.

5. Resultados Experimentais de Latencia
No cenario nominal sem falhas, a latencia mediana de confirmacao ficou em 14,2 ms com vazao sustentada de 1.840 operacoes por segundo. Sob injecao de falha silenciosa do lider, o tempo medio de recuperacao de visao foi de 82 ms, mantendo zero perda de operacoes ja confirmadas. A sobrecarga de CPU para verificacao em lote de assinaturas permaneceu abaixo de 19% em nucleos Cortex-A55.

6. Conclusao e Trabalhos Futuros
Os resultados demonstram que e viavel executar replicacao tolerante a falhas bizantinas em hardware de borda sem aceleracao dedicada. Trabalhos futuros incluem integracao com canais de radio LoRaWAN de alta latencia e prova formal automatizada de seguranca em TLA+.
