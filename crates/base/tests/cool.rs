//! In a file of its own, because the cap counts for the whole test program.
#![cfg(windows)]
use base::{cool, proc::NO_WINDOW};
use std::time::{Duration, Instant};

/// How much of the processor a busy program's own busy children got.
async fn share() -> f64 {
    let work = "const {Worker,isMainThread}=require('worker_threads'),os=require('os');\
        if(!isMainThread){const end=Date.now()+2500;while(Date.now()<end);}\
        else process.stdin.once('data',()=>{const c=require('child_process').spawn(process.execPath,['-e',\
        `const {Worker}=require('worker_threads'),os=require('os');const n=os.cpus().length;let left=n;const at=Date.now();\
        for(let i=0;i<n;i++)new Worker('const end=Date.now()+2500;while(Date.now()<end);',{eval:true}).on('exit',()=>{if(!--left){\
        const u=process.cpuUsage();console.log((u.user+u.system)/1000/(Date.now()-at)/n)}})`],{stdio:['ignore','inherit','inherit']});\
        c.on('exit',()=>process.exit())})";
    let mut child = tokio::process::Command::new("node").args(["-e", work]).creation_flags(NO_WINDOW)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    cool::join(&child);
    let mut stdin = child.stdin.take().unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut stdin, b"go\n").await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(60), child.wait_with_output()).await.unwrap().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn agents_and_what_they_start_share_half_of_the_processor() {
    let start = Instant::now();
    cool::set(true);
    let capped = share().await;
    assert!(capped < 0.6, "used {capped} of the processor");
    assert!(start.elapsed() < Duration::from_secs(50));
}
/// By hand on a quiet computer: `cargo test -p base --test cool -- --ignored --nocapture`
#[ignore]
#[tokio::test(flavor = "current_thread")]
async fn shows_the_difference() {
    cool::set(false);
    let free = share().await;
    cool::set(true);
    println!("without {free:.2}, with {:.2}", share().await);
}
