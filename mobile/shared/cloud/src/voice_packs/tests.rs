use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::PathBuf;
#[cfg(cmb_tts)]
use std::time::Instant;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().simple().to_string());
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn run(root: &Path, value: Value) -> Result<Value> {
    execute(serde_json::from_value(value)?, root)
}

#[test]
fn library_is_not_a_generic_file_api() {
    let dir = Temp::new();
    for cmd in [
        json!({"op":"library","path":"/etc"}),
        json!({"op":"acquire","base":"kokoro","url":"https://example.org"}),
        json!({"op":"acquire","base":"../../records"}),
        json!({"op":"acquire","base":"dictation"}),
        json!({"op":"acquire","base":"dictation","token":"../voice"}),
        json!({"op":"acquire","base":"dictation","token":"0123456789abcdef0123456789abcdef","url":"https://example.org"}),
        json!({"op":"import","name":"x","transcript":"","token":"../../etc"}),
        json!({"op":"erase","item":""}),
        json!({"op":"erase","item":"../"}),
        json!({"op":"erase","item":"tiny-q5_1.bin"}),
        json!({"op":"pronounce","voice":"pack:user:../","text":"你好","speed":1,"pitch":1}),
        json!({"op":"pronounce","voice":"pack:kokoro:-1","text":"你好","speed":1,"pitch":1}),
    ] { assert!(run(&dir.0,cmd).is_err()); }
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(),0);
}

pub(super) static TRANSFER_TEST: Mutex<()> = Mutex::new(());

#[test]
fn pairs_only_explicit_matching_documents_without_returning_their_contents() -> Result<()> {
    let dir = Temp::new();
    let token = "abcdabcdef0123456789abcdef012345";
    let first = dir.0.join(format!("inbox-{token}"));
    let other = dir.0.join(format!("inbox-{token}-pair"));
    let pcm: Vec<i16> = (0..48000).map(|i| if i%2 == 0 {16384} else {-16384}).collect();
    let wav = tempo::wave(&pcm,16000,1.,1.)?;
    let command = |pair: Value| run(&dir.0,json!({"op":"inspect","token":token,"pair":pair}));
    fs::write(&first,"\u{feff}hello\r\nfriend")?;
    fs::write(&other,&wav)?;
    for pair in [json!(["a.txt","b.wav"]), json!(["../a.txt","../a.wav"]),
                 json!(["a.wav","a.wav"]), json!(["a.md","a.wav"]), json!(["a.txt"])] {
        assert!(command(pair).is_err());
    }
    assert!(profiles(&dir.0.join("readers")).is_empty());
    let result = command(json!(["夏日.TXT","夏日.wav"]))?;
    let id = result["user"].as_str().unwrap();
    assert!(!result.to_string().contains("friend"));
    let p = Profile::read(&dir.0.join("readers").join(id))?;
    assert_eq!((p.name.as_str(),p.words.as_str()),("夏日","hello friend"));
    fs::write(&first,&wav)?;
    fs::write(&other,"hello friend")?;
    assert_eq!(command(json!(["夏日.WAV","夏日.txt"]))?["user"],id);
    Ok(())
}

#[test]
fn details_reuse_only_the_chosen_file_and_never_return_user_data() -> Result<()> {
    let _guard = TRANSFER_TEST.lock().unwrap();
    let dir = Temp::new();
    let token = "abcdabcdef0123456789abcdef012345";
    let file = dir.0.join(format!("inbox-{token}"));
    let pcm: Vec<i16> = (0..48000).map(|i| if i%2 == 0 {16384} else {-16384}).collect();
    fs::write(&file, tempo::wave(&pcm,16000,1.0,1.0)?)?;
    let job = run(&dir.0,json!({"op":"inspect","token":token}))?;
    assert_eq!(job,json!({"state":"details","wave":true}));
    assert!(!file.exists());
    let reply = json!({"op":"step","token":token,"payload":json!({"name":"Voice","transcript":"Sample"}).to_string()});
    let mut wrong = reply.clone();
    wrong["token"] = json!("../inbox");
    assert!(run(&dir.0,wrong).is_err());
    let result = run(&dir.0,reply.clone())?;
    assert_eq!(result["base"],"zipvoice");
    assert!(!result.to_string().contains("Sample"));
    let exported=run(&dir.0,json!({"op":"export","item":result["user"],"token":token}))?;
    assert_eq!(exported,json!({"state":"exported"}));
    let raw=fs::read(dir.0.join(format!("outbox-{token}")))?;
    profile::validate_reference(&raw)?;
    assert_eq!(user(&dir.0,&raw,"","")?["user"],result["user"]);
    assert!(!file.exists());
    assert!(run(&dir.0,reply).is_err());
    let vector = 0.2f32.to_le_bytes().repeat(510 * 256);
    fs::write(&file,vector)?;
    assert_eq!(run(&dir.0,json!({"op":"inspect","token":token}))?,json!({"state":"details","wave":false}));
    run(&dir.0,json!({"op":"discard","token":token}))?;
    assert!(!file.exists());
    Ok(())
}

#[test]
fn a_transfer_is_bounded_ordered_and_separate_from_user_files() {
    let _guard = TRANSFER_TEST.lock().unwrap();
    let dir = Temp::new();
    let token = "0123456789abcdef0123456789abcdef";
    let begin = |base:&str| run(&dir.0, json!({"op":"begin","base":base,"token":token}));
    let submit = |offset: usize, size: usize, data: &str| run(&dir.0, json!({
        "op":"step","token":token,"payload":json!({"offset":offset,"size":size,"data":data}).to_string()
    }));
    let size = BASES["chaowen"].bytes();
    let part = STANDARD.encode(vec![3; 384 * 1024]);
    assert!(begin("../chaowen").is_err());
    assert!(submit(0,size,&part).is_err());
    assert_eq!(begin("reference").unwrap()["base"], "zipvoice");
    assert!(submit(0,size,&part).is_err());
    for (start,total,data) in [(0,5,&part[..]),(0,size,"aGVsbG8="),(1,size,&part[..])] {
        begin("chaowen").unwrap();
        assert!(submit(start,total,data).is_err());
    }
    begin("chaowen").unwrap();
    assert!(begin("chaowen").is_err());
    assert_eq!(submit(0,size,&part).unwrap()["offset"],384 * 1024);
    assert!(submit(384 * 1024 * 3,size,&part).is_err());
    begin("chaowen").unwrap();
    run(&dir.0, json!({"op":"discard","token":token})).unwrap();
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(),0);
}

#[test]
#[ignore = "set CMB_SPEECH_FIXTURES to the directory containing original publisher files"]
fn universal_import_and_gateway_transfer_match_the_publisher() -> Result<()> {
    let _guard = TRANSFER_TEST.lock().unwrap();
    let fixtures = PathBuf::from(std::env::var("CMB_SPEECH_FIXTURES")?);
    let dir = Temp::new();
    let root = &dir.0;
    for (id, meta) in BASES.iter() {
        assert_ne!(id, "dictation");
        if id != "chaowen" { continue; }
        let data = fs::read(fixtures.join(meta.single_source().unwrap().rsplit('/').next().unwrap()))?;
        let result = user(root,&data,"","")?;
        assert_eq!(result["installed"], id.as_str());
        meta.verify(&root.join("readers").join(id))?;
        run(root,json!({"op":"erase","item":id}))?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        run(root,json!({"op":"begin","base":id,"token":token}))?;
        let mut offset = 0;
        for piece in data.chunks(384 * 1024) {
            let result = run(root, json!({"op":"step","token":token,
                "payload":json!({"size":data.len(),"data":STANDARD.encode(piece),"offset":offset}).to_string()}))?;
            offset += piece.len();
            if offset < data.len() { assert_eq!(result["offset"], offset); }
            else { assert_eq!(result["installed"], id.as_str()); }
        }
        meta.verify(&root.join("readers").join(id))?;
        let mut corrupt = data;
        corrupt[112] ^= 1;
        assert!(user(root, &corrupt,"","").is_err());
        meta.verify(&root.join("readers").join(id))?;
    }
    Ok(())
}

#[test]
fn speed_is_independent_of_pitch_and_wave_rejects_silent_references() {
    let silent = vec![0; 48000];
    for speed in [0.75,1.0,1.5,2.0] {
        for pitch in [0.7,1.0,1.4] {
            let wav = tempo::wave(&silent,16000,speed,pitch).unwrap();
            assert_eq!(wav.len(),44 + 2*(48000.0 / speed).round() as usize);
            assert!(profile::wave(&wav).is_err());
        }
    }
}

#[test]
fn local_collections_offer_only_labels_then_import_the_selected_pair() -> Result<()> {
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};
    let _guard = TRANSFER_TEST.lock().unwrap();
    let dir = Temp::new();
    let token = "abcdabcdef0123456789abcdef012345";
    let file = dir.0.join(format!("inbox-{token}"));
    let wav = tempo::wave(&[1000,-1000].repeat(24000),16000,1.0,1.0)?;
    let inspect = |hash: &str| -> Result<Value> {
        let mut archive = ZipWriter::new(fs::File::create_new(&file)?);
        archive.set_comment("2".repeat(40))?;
        let mut add = |path:&str,data:&[u8]| -> Result<()> {
            archive.start_file(path,SimpleFileOptions::default())?;
            archive.write_all(data)?;
            Ok(())
        };
        let recipe = json!({"label":"Gentle","ref_audio":"clips/A.wav","ref_text":"Private words","ref_sha256":hash});
        add("pack-main/meta/recipes.json",json!({"recipes":{"example":{"a":recipe,"b":recipe}}}).to_string().as_bytes())?;
        add("pack-main/meta/characters.json",br#"{"example":{"display_name":"Friend"}}"#)?;
        add("pack-main/clips/A.wav",&wav)?;
        add("pack-main/clips/B.wav",&wav)?;
        add("pack-main/clips/B.txt","第二段内容".as_bytes())?;
        add("pack-main/setup.py", b"ignored")?;
        add("pack-main/../bad.wav",&wav)?;
        add("pack-main/../bad.txt",b"ignored")?;
        archive.finish()?;
        let state = run(&dir.0,json!({"op":"inspect","token":token}))?;
        assert!(!file.exists());
        assert_eq!(state,json!({"state":"details","options":["Friend · Gentle","B"]}));
        Ok(state)
    };
    let pick = |choice| run(&dir.0,json!({"op":"step","token":token,
        "payload":json!({"choice":choice}).to_string()}));
    inspect("incorrect")?;
    assert!(pick(0).is_err());
    inspect("")?;
    assert!(pick(2).is_err());
    inspect("")?;
    run(&dir.0,json!({"op":"discard","token":token}))?;
    assert!(pick(1).is_err());
    assert!(profiles(&dir.0.join("readers")).is_empty());
    for i in [1,0] {
        inspect("")?;
        let result = pick(i)?;
        let meta = Profile::read(&dir.0.join("readers").join(result["user"].as_str().unwrap()))?;
        assert_eq!(meta.words, if i==0 {"Private words"} else {"第二段内容"});
        assert!(!file.exists());
    }
    assert_eq!(profiles(&dir.0.join("readers")).len(),2);
    Ok(())
}

fn user(root: &Path, bytes: &[u8], name: &str, words: &str) -> Result<Value> {
    let id=uuid::Uuid::new_v4().simple().to_string();
    let file=root.join(format!("inbox-{id}"));
    fs::write(&file,bytes)?;
    let result=run(root,json!({"op":"import","token":id,"name":name,"transcript":words}));
    assert!(!file.exists());
    result
}

#[test]
fn wav_formats_normalize_and_strip_metadata() -> Result<()> {
    let pcm: Vec<i16> = (0..48000).map(|i| if i%2 == 0 {16384} else {-16384}).collect();
    let clean = tempo::wave(&pcm,16000,1.0,1.0)?;
    for (kind,width) in [(1u16,2usize),(1,3),(1,4),(3,4)] {
        let mut wave=clean[..44].to_vec();
        wave[20..22].copy_from_slice(&kind.to_le_bytes());
        wave[28..32].copy_from_slice(&(width as u32*16000).to_le_bytes());
        wave[32..34].copy_from_slice(&(width as u16).to_le_bytes());
        wave[34..36].copy_from_slice(&(8*width as u16).to_le_bytes());
        wave[40..44].copy_from_slice(&(pcm.len() as u32*width as u32).to_le_bytes());
        for &x in &pcm {
            if kind==3 { wave.extend_from_slice(&(x as f32/32768.0).to_le_bytes()); }
            else { wave.extend_from_slice(&((x as i32)<<16).to_le_bytes()[4-width..]); }
        }
        wave.extend_from_slice(b"LIST\x06\0\0\0secret");
        let size = wave.len() as u32-8;
        wave[4..8].copy_from_slice(&size.to_le_bytes());
        let dir=Temp::new();
        let stage=dir.0.join("stage");
        let input=dir.0.join("voice.wav");
        fs::write(&input,&wave)?;
        let p=Profile::new(&input,"My voice".to_owned(),"Hi".to_owned(),&stage)?;
        assert_eq!(p.verify(&stage)?, clean);
        if kind==3 {
            wave[44..48].copy_from_slice(&f32::NAN.to_le_bytes());
            assert!(profile::wave(&wave).is_err());
        }
    }
    Ok(())
}

#[test]
fn bad_imports_leave_no_profiles_or_temporary_files() {
    let _guard = TRANSFER_TEST.lock().unwrap();
    let dir = Temp::new();
    let mut bogus=vec![0u8;40];
    bogus[..4].copy_from_slice(b"PK\x03\x04");
    bogus[18..22].copy_from_slice(b"PK\x05\x06");
    bogus[28..30].copy_from_slice(&u16::MAX.to_le_bytes());
    for raw in [bogus,b"RIFF".to_vec(), b"PK\x03\x04".to_vec(),vec![0xff;510*256*4], vec![0;510*256*4]] {
        assert!(user(&dir.0,&raw,"Demo","").is_err());
    }
    assert_eq!(run(&dir.0,json!({"op":"library"})).unwrap()["users"],json!([]));
    assert!(!dir.0.join("readers/.stage").exists());
}

#[test]
#[cfg(cmb_tts)]
#[ignore = "set CMB_SPEECH_FIXTURES to local publisher archives and a non-personal reference"]
fn publisher_models_and_custom_voices() -> Result<()> {
    let _guard = TRANSFER_TEST.lock().unwrap();
    let fixtures=PathBuf::from(std::env::var("CMB_SPEECH_FIXTURES")?);
    let dir = Temp::new();
    let root = &dir.0;
    for (base,file) in [("chaowen","test-chinese.tar.bz2"),("kokoro","kokoro.tar.bz2"),("zipvoice","zipvoice-base.zip")] {
        let id=uuid::Uuid::new_v4().simple().to_string();
        fs::copy(fixtures.join(file),root.join(format!("inbox-{id}")))?;
        let start=Instant::now();
        run(root,json!({"op":"acquire","base":base,"token":id}))?;
        eprintln!("time {base} install {:?}",start.elapsed());
    }
    assert_eq!(library(&root.join("readers"))["speakers"].as_array().unwrap().len(),103);
    if fixtures.join("official.pt").exists() {
        let official=user(root,&fs::read(fixtures.join("official.pt"))?,"Test","")?;
        assert_eq!(official["base"],"kokoro");
        let id=format!("pack:user:{}",official["user"].as_str().unwrap());
        let request=serde_json::from_value(json!({"op":"pronounce","voice":id,"text":"你好，欢迎你。","speed":1,"pitch":1}))?;
        assert!(audio(request,root)?.len()>9000);
        let mut mismatch=fs::read(fixtures.join("official.pt"))?;
        let n=mismatch.len();
        mismatch[n-98+32]^=1;
        assert!(user(root,&mismatch,"Invalid","").is_err());
        run(root,json!({"op":"erase","item":official["user"]}))?;
    }
    if fixtures.join("Vector.zip").exists() {
        let packed=user(root,&fs::read(fixtures.join("Vector.zip"))?,"","")?;
        for name in ["custom.pt","custom.safetensors"] {
            assert_eq!(user(root,&fs::read(fixtures.join(name))?,"Same","")?["user"],packed["user"]);
        }
        assert_eq!(packed["base"],"kokoro");
        run(root,json!({"op":"erase","item":packed["user"]}))?;
        let sample=user(root,&fs::read(fixtures.join("Sample.zip"))?,"","")?;
        assert_eq!(sample["base"],"zipvoice");
        run(root,json!({"op":"erase","item":sample["user"]}))?;
    }
    let vector=fs::read(fixtures.join("kokoro/voices.bin"))?;
    let p=user(root,&vector[..510*256*4],"Vector","")?;
    let wave=fs::read(fixtures.join("synthetic.wav"))?;
    assert!(user(root,&wave,"Example","").is_err());
    let words="你好，欢迎你来到这里。接下来请用中文回答我的问题。";
    let q=user(root,&wave,"Example",words)?;
    let duplicate=user(root,&wave,"Duplicate",words)?;
    assert_eq!(duplicate["user"],q["user"]);
    let state=library(&root.join("readers"));
    assert!(!state.to_string().contains(words));
    assert_eq!(state["users"].as_array().unwrap().len(),2);
    for voice in ["pack:chaowen".into(),"pack:kokoro:0".into(),
            format!("pack:user:{}",p["user"].as_str().unwrap()),format!("pack:user:{}",q["user"].as_str().unwrap())] {
        let mut first=0.0;
        for speed in [1.0,2.0] {
            if speed==2.0 {
                let r=run(root,json!({"op":"prepare","voice":voice,"text":"你好，很高兴认识你。"}))?;
                assert_eq!(r["state"],"prepared");
                assert!(r.get("wav").is_none());
            }
            let now=Instant::now();
            let request=serde_json::from_value(json!({"op":"pronounce","voice":voice,"text":"你好，很高兴认识你。","speed":speed,"pitch":1}))?;
            let wav=audio(request,root)?;
            let rate=u32::from_le_bytes(wav[24..28].try_into()?);
            if speed == 1.0 && voice.ends_with(q["user"].as_str().unwrap()) {
                let peak = wav[44..].chunks_exact(2)
                    .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs()).max().unwrap();
                assert!(peak > 0 && peak <= (0.96 * i16::MAX as f32) as u16);
            }
            let length=(wav.len()-44) as f32 / 2.0 / rate as f32;
            eprintln!("time {} {speed}x {:?} -> {length:.2}s",voice.split(':').nth(1).unwrap(),now.elapsed());
            assert!(length > 0.25 && length < 10.0);
            if speed==1.0 { first=length; } else { assert!((1.65..2.4).contains(&(first/length))); }
        }
    }
    run(root,json!({"op":"erase","item":"zipvoice"}))?;
    assert_eq!(library(&root.join("readers"))["users"].as_array().unwrap().len(),2);
    run(root,json!({"op":"erase","item":p["user"]}))?;
    assert_eq!(library(&root.join("readers"))["users"].as_array().unwrap().len(),1);
    Ok(())
}
