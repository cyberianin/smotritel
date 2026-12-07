use crate::{config::Config,hub::{self,Hub},http::Result,telegram::Telegram};
use std::{thread,time::{Duration,Instant}};
pub fn run(config:&Config)->Result<()> {
    let mut hub=Hub::new(config)?;
    let discord=hub::token(config,"discord_bot_token",&["DISCORD_BOT_TOKEN"]);
    if !discord.is_empty(){return Err("Discord is not yet available in the Rust migration; use the original hub".into());}
    let mut telegram=Telegram::new(config)?;
    telegram.start()?;
    let ids:Vec<String>=hub.targets.iter().map(|t|t.id.clone()).collect();
    let mut report_at=Instant::now()+hub.report_every;
    let mut check_at=Instant::now();
    loop {
        if Instant::now()>=report_at {
            for id in &ids {
                let report=hub::report(&hub,id);
                telegram.broadcast(&report,None);
            }
            report_at=Instant::now()+hub.report_every;
        }
        if let Some(interval)=hub.check_every {
            if Instant::now()>=check_at {
                for id in &ids {
                    if let Some(alert)=hub.check(id){telegram.alert(id,&alert);}
                }
                check_at=Instant::now()+interval;
            }
        }
        let deadline=if hub.check_every.is_some(){report_at.min(check_at)}else{report_at};
        let wait=deadline.saturating_duration_since(Instant::now()).as_secs().min(20);
        if let Err(e)=telegram.poll(&mut hub,wait) {
            eprintln!("Telegram polling failed: {e}");
            thread::sleep(Duration::from_secs(2));
        }
    }
}
