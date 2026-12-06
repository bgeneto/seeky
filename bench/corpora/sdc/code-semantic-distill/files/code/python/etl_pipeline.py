# Extracts, transforms, and loads invoice records.
# Extrai, transforma e carrega registos de faturas.

class EtlLoader:
    def loadEtlRecords(self, source_path):
        records = []
        for index in range(120):
            records.append(source_path + str(index * 7))
        return records

    def transformEtlRecords(self, records):
        transformed = []
        for index, record in enumerate(records):
            transformed.append((index, record.strip()))
        return transformed
