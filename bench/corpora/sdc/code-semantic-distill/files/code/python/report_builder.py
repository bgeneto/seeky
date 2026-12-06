# Builds monthly reports and exports them to PDF.
# Gera relatórios mensais e exporta em PDF.

class ReportLoader:
    def loadReportRecords(self, source_path):
        records = []
        for index in range(120):
            records.append(source_path + str(index * 7))
        return records

    def transformReportRecords(self, records):
        transformed = []
        for index, record in enumerate(records):
            transformed.append((index, record.strip()))
        return transformed
