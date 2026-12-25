//! Диагностический запуск импорта на реальных файлах из `data/`.
//!
//! `cargo run --example analyze`

use import_backend::repository::InMemoryRepository;
use import_backend::service::ImportService;
use import_backend::source::UploadedFile;
use std::sync::Arc;

fn main() {
    let main = std::fs::read("data/raspisanie_gpt.xlsx").expect("основной файл");
    let additional = std::fs::read("data/grafik_nagruzka_2026.xlsx").expect("дополнительный файл");
    let service = ImportService::new(Arc::new(InMemoryRepository::new()));
    let response = service
        .preview(vec![
            UploadedFile {
                name: "raspisanie_gpt.xlsx".to_string(),
                role: None,
                bytes: main,
            },
            UploadedFile {
                name: "grafik_nagruzka_2026.xlsx".to_string(),
                role: None,
                bytes: additional,
            },
        ])
        .expect("preview");

    let data = service.data(response.import_id).expect("data");
    let validation = import_backend::validate::validate_dataset(&data.dataset);
    let validation_errors: Vec<_> = validation
        .iter()
        .filter(|i| i.severity == import_backend::report::Severity::Error)
        .collect();
    println!("validation issues: {}, errors: {}", validation.len(), validation_errors.len());
    for e in &validation_errors {
        println!("VALIDATION ERROR {:?} {} {:?} {:?} {:?} {}", e.code, e.file, e.sheet, e.row, e.column, e.message);
    }
    let out = serde_json::json!({
        "import_id": response.import_id,
        "summary": response.report.summary,
        "statistics": response.report.statistics,
        "counts_by_code": response.report.counts_by_code(),
        "report": response.report,
        "dataset": data.dataset,
    });
    let path = r"C:\Users\user\AppData\Local\Temp\opencode\analyze.json";
    std::fs::write(path, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    println!("summary: {:?}", response.report.summary);
    println!("dataset: {:?}", response.report.statistics.dataset);
    println!("written {}", path);
}
