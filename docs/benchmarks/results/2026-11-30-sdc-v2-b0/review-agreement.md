# Reviewer agreement by category

Log: `sdc-v2-dev.deepseek-v4.1-flash.prompt-v1.jsonl` - 302 of 302 pooled queries reviewed; 3784 of 7945 compared pairs changed (47.63 %); a category below 70.00 % agreement is flagged low confidence.

| Category | Queries | Compared pairs | Changed pairs | Agreement | Low confidence | Verdicts |
|---|---:|---:|---:|---:|---|---|
| `conceptual` | 37 | 982 | 251 | 74.44 % |  | accept 1, fix_grades 25, reject 2, fix_query 9 |
| `cross_language` | 34 | 638 | 34 | 94.67 % |  | accept 1, fix_grades 11, reject 6, fix_query 16 |
| `exact_identifier` | 40 | 1405 | 663 | 52.81 % | **low** | fix_grades 2, reject 38 |
| `exploratory` | 35 | 756 | 163 | 78.44 % |  | accept 4, fix_grades 27, reject 1, fix_query 3 |
| `filename_partial` | 40 | 1264 | 734 | 41.93 % | **low** | fix_grades 8, reject 26, fix_query 3, needs_adjudication 3 |
| `known_item` | 44 | 1529 | 1047 | 31.52 % | **low** | fix_grades 2, reject 40, fix_query 1, needs_adjudication 1 |
| `mixed_semantic_metadata` | 23 | 89 | 26 | 70.79 % |  | accept 2, fix_grades 21 |
| `needle_in_haystack` | 49 | 1282 | 866 | 32.45 % | **low** | reject 43, fix_query 4, needs_adjudication 2 |
