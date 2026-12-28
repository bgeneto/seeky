use super::*;
use seeky_core::{CancelToken, ImageInput, OcrCapabilityIdentity, OcrLine, OcrPageText};
use std::sync::Mutex;

struct Reads(OcrCapabilityIdentity);

impl OcrEngine for Reads {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.0
    }

    fn supported_languages(&self) -> &[String] {
        &[]
    }

    fn recognize_page_detailed(
        &self,
        _image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> std::result::Result<OcrPageText, InferError> {
        let line = OcrLine {
            text: "a line".into(),
            confidence: None,
        };
        Ok(OcrPageText {
            text: String::new(),
            lines: vec![line; 24],
            mean_confidence: None,
            stage_timings: None,
        })
    }
}

#[derive(Clone, Copy, Debug)]
enum Answer {
    Reads,
    Fails,
    LacksMemory,
}

/// The verdict when the packs answer in this order, and who was asked.
fn verdict(answers: &[Answer]) -> (Proof, Vec<String>) {
    let asked = Mutex::new(Vec::new());
    let open = |folder: &Path| -> Result<Arc<dyn OcrEngine>> {
        let mut asked = asked.lock().unwrap();
        let answer = answers[asked.len()];
        asked.push(folder.display().to_string());
        match answer {
            Answer::Reads => Ok(Arc::new(Reads(OcrCapabilityIdentity::Asset {
                asset_id: "ocr/made-up".into(),
                revision: "1".into(),
            }))),
            Answer::Fails => Err(InferError::NonFiniteOutput.into()),
            Answer::LacksMemory => Err(InferError::Io(std::io::ErrorKind::OutOfMemory).into()),
        }
    };
    let proof = prove(open, Path::new("new"), Path::new("old"));
    (proof, asked.into_inner().unwrap())
}

// SPEC-0013-R49: only a pack that fails twice, beside one that reads, is
// refused.
#[test]
fn a_new_ocr_pack_gets_a_second_try_before_it_is_refused() {
    use Answer::{Fails, LacksMemory, Reads};
    let cases: [(&[Answer], Proof); 6] = [
        (&[Reads], Proof::Works),
        (&[LacksMemory], Proof::CannotTell),
        (&[Fails, Fails], Proof::CannotTell),
        (&[Fails, Reads, Reads], Proof::Works),
        (&[Fails, Reads, LacksMemory], Proof::CannotTell),
        (&[Fails, Reads, Fails], Proof::Broken),
    ];
    for (answers, proof) in cases {
        let (found, asked) = verdict(answers);
        assert_eq!(found, proof, "{answers:?}");
        assert_eq!(asked, ["new", "old", "new"][..answers.len()]);
    }
}
