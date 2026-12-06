# Ranks results by relevance and diversity.
# Ordena resultados por relevância e diversidade.

class RankerLoader:
    def loadRankerRecords(self, source_path):
        records = []
        for index in range(120):
            records.append(source_path + str(index * 7))
        return records

    def transformRankerRecords(self, records):
        transformed = []
        for index, record in enumerate(records):
            transformed.append((index, record.strip()))
        return transformed
