//! Portuguese and English function words of a plain search (ADR-0104,
//! SPEC-0010-R63).
//!
//! Closed word classes only: articles, prepositions and their contractions,
//! pronouns, conjunctions, common adverbs, and the forms of the auxiliary
//! verbs. What happens to a word depends on the index that is searched
//! ([`crate::high_df`]): a very common one leaves the query, a less common one
//! is searched as a whole word, and a rare one is a word like any other.
//!
//! Left out on purpose, because the index folds case and they are also common
//! names, acronyms, or content words: `sao` (São Carlos), `eu`, `us`, `tem`,
//! `sem`, `ti`, `si`, `ai`, `may`, `who`, `num`, `alias`, `except`, `mine`,
//! `contra`, `segundo`, `estado`, `poder`. A wide short one is searched as a
//! whole word, which is cheap.
//!
//! The index keeps every word. This is not an analyzer stop-word list.

/// Portuguese, folded like the index, in byte order.
#[rustfmt::skip]
const PORTUGUESE: [&str; 365] = [
    "a", "acerca", "afora", "agora", "ainda", "alem", "algo", "alguem", "algum", "alguma",
    "algumas", "alguns", "ambas", "ambos", "ante", "antes", "ao", "aonde", "aos", "apenas",
    "apos", "aquela", "aquelas", "aquele", "aqueles", "aquem", "aqui", "aquilo", "as", "assim",
    "ate", "atraves", "bastante", "cada", "com", "comigo", "como", "conforme", "conosco",
    "consigo", "contigo", "contudo", "convosco", "cuja", "cujas", "cujo", "cujos", "da", "dali",
    "daquela", "daquelas", "daquele", "daqueles", "daqui", "daquilo", "das", "de", "dela",
    "delas", "dele", "deles", "demais", "dentre", "dentro", "depois", "desde", "dessa",
    "dessas", "desse", "desses", "desta", "destas", "deste", "destes", "deve", "devem",
    "devera", "deverao", "deveria", "deveriam", "devia", "deviam", "diante", "disso", "disto",
    "do", "dos", "dum", "duma", "dumas", "duns", "durante", "e", "ela", "elas", "ele", "eles",
    "em", "embora", "enquanto", "entao", "entre", "entretanto", "era", "eram", "eramos", "eras",
    "essa", "essas", "esse", "esses", "esta", "estamos", "estando", "estao", "estar", "estara",
    "estarao", "estaria", "estas", "estava", "estavam", "estavamos", "este", "esteja",
    "estejam", "estejamos", "estes", "esteve", "estive", "estivemos", "estiver", "estiveram",
    "estiverem", "estivesse", "estivessem", "estou", "etc", "exceto", "foi", "fomos", "for",
    "foram", "forem", "formos", "fosse", "fossem", "fossemos", "fui", "ha", "haja", "hajam",
    "havendo", "haver", "havera", "haverao", "haveria", "havia", "haviam", "houve", "houver",
    "houveram", "houverem", "houvesse", "inclusive", "isso", "isto", "ja", "jamais", "la",
    "lhe", "lhes", "mais", "mas", "me", "mediante", "menos", "mesma", "mesmas", "mesmo",
    "mesmos", "meu", "meus", "mim", "minha", "minhas", "muita", "muitas", "muito", "muitos",
    "na", "nada", "nao", "naquela", "naquelas", "naquele", "naqueles", "naquilo", "nas", "nela",
    "nelas", "nele", "neles", "nem", "nenhum", "nenhuma", "nessa", "nessas", "nesse", "nesses",
    "nesta", "nestas", "neste", "nestes", "ninguem", "nisso", "nisto", "no", "nos", "nossa",
    "nossas", "nosso", "nossos", "numa", "numas", "nunca", "o", "onde", "os", "ou", "outra",
    "outras", "outrem", "outro", "outros", "para", "pela", "pelas", "pelo", "pelos", "perante",
    "pode", "podem", "podera", "poderao", "poderia", "poderiam", "podia", "podiam", "pois",
    "por", "porem", "porquanto", "porque", "portanto", "pouca", "poucas", "pouco", "poucos",
    "pra", "pras", "quais", "quaisquer", "qual", "qualquer", "quando", "quanta", "quantas",
    "quanto", "quantos", "quao", "quase", "que", "quem", "se", "seja", "sejam", "sejamos",
    "sempre", "senao", "sendo", "ser", "sera", "serao", "serei", "seremos", "seria", "seriam",
    "seriamos", "seu", "seus", "sido", "sim", "so", "sob", "sobre", "somente", "somos", "sou",
    "sua", "suas", "tais", "tal", "talvez", "tambem", "tanta", "tantas", "tanto", "tantos",
    "tao", "te", "temos", "tendo", "tenha", "tenham", "tenhamos", "tenho", "ter", "tera",
    "terao", "terei", "teremos", "teria", "teriam", "teu", "teus", "teve", "tido", "tinha",
    "tinham", "tinhamos", "tive", "tivemos", "tiver", "tiveram", "tiverem", "tivesse",
    "tivessem", "toda", "todas", "todavia", "todo", "todos", "tras", "tu", "tua", "tuas",
    "tudo", "um", "uma", "umas", "uns", "vai", "vamos", "vao", "varias", "varios", "voce",
    "voces", "vos", "vossa", "vossas", "vosso", "vossos", "vou",
];

/// English, folded like the index, in byte order.
#[rustfmt::skip]
const ENGLISH: [&str; 203] = [
    "a", "about", "above", "across", "after", "again", "against", "all", "along", "also",
    "although", "always", "am", "amid", "among", "amongst", "an", "and", "another", "any",
    "anyone", "anything", "are", "aren", "around", "as", "at", "be", "because", "been",
    "before", "behind", "being", "below", "beside", "besides", "between", "beyond", "both",
    "but", "by", "can", "cannot", "could", "couldn", "despite", "did", "didn", "do", "does",
    "doesn", "doing", "done", "down", "during", "each", "either", "etc", "even", "ever",
    "every", "everyone", "everything", "few", "for", "from", "further", "had", "hadn", "has",
    "hasn", "have", "having", "he", "hence", "her", "here", "hers", "herself", "him", "himself",
    "his", "how", "however", "i", "if", "in", "inside", "into", "is", "isn", "it", "its",
    "itself", "just", "least", "less", "like", "ll", "many", "me", "might", "more", "most",
    "much", "must", "my", "myself", "neither", "never", "no", "none", "nor", "not", "nothing",
    "of", "off", "on", "once", "only", "onto", "or", "other", "ought", "our", "ours",
    "ourselves", "out", "outside", "over", "own", "per", "regarding", "same", "several",
    "shall", "she", "should", "shouldn", "since", "so", "some", "someone", "something", "still",
    "such", "than", "that", "the", "their", "theirs", "them", "themselves", "then", "there",
    "therefore", "these", "they", "this", "those", "though", "through", "throughout", "thus",
    "till", "to", "too", "toward", "towards", "under", "unless", "until", "up", "upon", "ve",
    "very", "was", "wasn", "we", "were", "weren", "what", "when", "where", "whereas", "whether",
    "which", "while", "whom", "whose", "why", "will", "with", "within", "without", "would",
    "wouldn", "yet", "you", "your", "yours", "yourself", "yourselves",
];

/// Whether a folded term is a Portuguese or English function word.
#[must_use]
pub(crate) fn is_function_word(folded: &str) -> bool {
    PORTUGUESE.binary_search(&folded).is_ok() || ENGLISH.binary_search(&folded).is_ok()
}

/// Every word of the list, in a fixed order, for the version of the rules.
pub(crate) fn all() -> impl Iterator<Item = &'static str> {
    PORTUGUESE.into_iter().chain(ENGLISH)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0010-R63: the lookup is a binary search over folded text.
    #[test]
    fn function_word_list_is_sorted_folded_and_unique() {
        for list in [&PORTUGUESE[..], &ENGLISH[..]] {
            assert!(list.windows(2).all(|pair| pair[0] < pair[1]));
            for word in list {
                let mut folded = String::new();
                crate::bm25::fold_into(word, &mut folded);
                assert_eq!(&folded, word);
            }
        }
        for word in [
            "de", "do", "da", "no", "na", "e", "em", "nao", "the", "of", "in",
        ] {
            assert!(is_function_word(word), "{word}");
        }
        for word in [
            "sao", "eu", "alias", "tem", "sem", "us", "may", "who", "contra", "contrato", "",
        ] {
            assert!(!is_function_word(word), "{word}");
        }
    }
}
