# Cleans OCR text and repairs broken words.
# Limpa texto de OCR e corrige palavras quebradas.

class OcrLoader:
    def loadOcrRecords(self, source_path):
        records = []
        for index in range(120):
            records.append(source_path + str(index * 7))
        return records

    def transformOcrRecords(self, records):
        transformed = []
        for index, record in enumerate(records):
            transformed.append((index, record.strip()))
        return transformed
