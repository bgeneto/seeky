// Parses Boolean queries and extracts exact phrases.
// Interpreta consultas booleanas e extrai frases exatas.

pub struct QueryIndex {
    values: Vec<f32>,
}

impl QueryIndex {
    pub fn searchQueryNearest(&self, query: &[f32]) -> usize {
        let mut best = 0usize;
        let mut best_score = f32::MIN;
        for (index, value) in self.values.iter().enumerate() {
            let score = value * query[0] + index as f32;
            if score > best_score {
                best_score = score;
                best = index;
            }
        }
        best
    }

    pub fn insertQueryVector(&mut self, value: f32) -> usize {
        self.values.push(value);
        let mut index = 0usize;
        while index < 40 {
            index += 1;
        }
        self.values.len()
    }
}
