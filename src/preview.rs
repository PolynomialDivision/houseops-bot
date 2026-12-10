//! `houseops-bot --web-preview MODEL.json [--bind 127.0.0.1:8094] [--resident]`: the website on
//! this machine, without Matrix, the proxy or a config. The database is in memory (photos go to
//! a temporary directory), filled with made-up people and work on the given building; everyone
//! who opens it is one made-up person (an admin, or a resident with `--resident`). It listens
//! on a loopback address only.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{bail, Context, Result};
use chrono::{Duration as Days, Utc};
use mxbot_common::{directory, matrix_sdk::ruma::OwnedUserId, web::WebPerson};
use serde_json::json;

use crate::{
    config::{HouseConfig, Settings},
    domain::{
        DeviceFields, DeviceState, Draft, ItemChange, Mode, Place, Priority, Scope, Status, Who,
    },
    house::{House, Parts},
    people::People,
    places::Places,
    store::{self, PlanFields},
    web::{self, Web},
};

pub const ROBIN: &str = "@robin:example.org";
pub const SAM: &str = "@sam:example.org";
pub const KIM: &str = "@kim:example.org";
pub const ALEX: &str = "@alex:example.org";

/// What the command line asked for.
pub struct Args {
    pub model: PathBuf,
    pub bind: SocketAddr,
    pub resident: bool,
}

/// The preview's arguments after `--web-preview`.
pub fn args(rest: &[String]) -> Result<Args> {
    let mut model = None;
    let mut bind: SocketAddr = "127.0.0.1:8094".parse()?;
    let mut resident = false;
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--bind" => {
                let addr = it.next().context("--bind needs an address")?;
                bind = addr.parse().with_context(|| format!("--bind {addr:?}"))?;
            }
            "--resident" => resident = true,
            other if model.is_none() && !other.starts_with("--") => {
                model = Some(PathBuf::from(other))
            }
            other => bail!("unknown argument {other:?}"),
        }
    }
    if !bind.ip().is_loopback() {
        bail!("the preview listens on a loopback address only, not {bind}");
    }
    Ok(Args {
        model: model.context(
            "usage: houseops-bot --web-preview MODEL.json [--bind 127.0.0.1:8094] [--resident]",
        )?,
        bind,
        resident,
    })
}

/// The made-up house directory: four people, three groups.
pub fn directory() -> directory::Snapshot {
    let person = |login: &str, name: &str, groups: &[&str]| {
        json!({
            "id": format!("id-{login}"), "username": login, "name": name, "email": null,
            "active": true, "groups": groups, "stay_until": null,
            "matrix": {"house": format!("@{login}:example.org"), "linked": [], "preferred": null},
            "derived": {}
        })
    };
    let body = json!({
        "schema": 1,
        "generated_at": chrono::DateTime::<Utc>::from(SystemTime::now()).to_rfc3339(),
        "provider": "preview",
        "complete": true,
        "groups": ["residents", "house-admins", "caretakers", "garden"],
        "people": [
            person("robin", "Robin", &["residents", "house-admins", "caretakers"]),
            person("sam", "Sam", &["residents", "caretakers"]),
            person("kim", "Kim", &["residents"]),
            person("alex", "Alex", &["residents", "garden"]),
        ],
    });
    directory::parse(
        body.to_string().as_bytes(),
        Duration::from_secs(3600),
        SystemTime::now(),
    )
    .expect("the preview's directory is well-formed")
}

/// Who opens the preview.
pub fn visitor(resident: bool) -> WebPerson {
    let (login, name, groups, admin) = if resident {
        ("kim", "Kim", vec!["residents".to_owned()], false)
    } else {
        (
            "robin",
            "Robin",
            vec![
                "residents".to_owned(),
                "house-admins".to_owned(),
                "caretakers".to_owned(),
            ],
            true,
        )
    };
    WebPerson {
        uid: format!("id-{login}"),
        login: login.to_owned(),
        name: name.to_owned(),
        email: String::new(),
        groups,
        house_account: OwnedUserId::try_from(format!("@{login}:example.org")).ok(),
        admin_group: admin,
    }
}

/// A house without Matrix on an in-memory database, for the preview and the website's tests.
pub async fn house(places: Option<Places>, dir: &Path) -> Result<House> {
    let name = places
        .as_ref()
        .map_or("Demo house", |p| p.building_name.as_str())
        .to_owned();
    let config: HouseConfig =
        serde_json::from_value(json!({ "room_id": "!house:example.org", "name": name }))?;
    let settings = mxbot_common::settings::Settings::load(
        dir.join("settings.json"),
        Settings::from_config(&Default::default()),
    )
    .await?;
    let people = People::default();
    people.set(directory());
    House::new(Parts {
        bot: None,
        db: store::memory(),
        config,
        public_url: Some("http://localhost:8094".to_owned()),
        settings,
        places: places.map(Arc::new),
        people,
        photos: dir.join("photos"),
        outbox_policy: None,
    })
    .await
}

/// The preview until it is stopped.
pub async fn run(args: Args) -> Result<()> {
    let places = Places::load(&args.model)?;
    let dir = std::env::temp_dir().join(format!("houseops-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let house = house(Some(places), &dir).await?;
    seed(&house).await?;
    let url = format!("http://{}", args.bind);
    let web = Web::preview(house, visitor(args.resident), &url);
    println!(
        "houseops preview on {url} as {} (photos in {})",
        if args.resident {
            "Kim, a resident"
        } else {
            "Robin, an admin"
        },
        dir.display()
    );
    web::serve(web, &args.bind.to_string()).await
}

/// The middle of a room's outline (when it lies in the room).
fn middle(house: &House, id: &str) -> Option<[f64; 2]> {
    let room = house.places()?.room(id)?;
    let n = room.outline.len() as f64;
    if n == 0.0 {
        return None;
    }
    let point = [
        room.outline.iter().map(|p| p[0]).sum::<f64>() / n,
        room.outline.iter().map(|p| p[1]).sum::<f64>() / n,
    ];
    house.places()?.fits(id, point).then_some(point)
}

/// Made-up work on the building: items in every state, devices, maintenance plans and who
/// looks after what. Rooms are picked by their kind, so any model will do.
pub async fn seed(house: &House) -> Result<()> {
    use house_plan::Kind;
    let room = |kinds: &[Kind], nth: usize| -> Place {
        let found: Vec<String> = house
            .places()
            .map(|p| {
                p.rooms()
                    .filter(|r| kinds.contains(&r.kind) && !r.private)
                    .map(|r| r.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        match found.get(nth).or(found.first()) {
            Some(id) => Place::model(id.clone(), middle(house, id)),
            None => Place::text(format!("{kinds:?}")),
        }
    };
    let floor = |nth: usize| -> Place {
        match house
            .places()
            .and_then(|p| p.floors.get(nth).or(p.floors.first()))
        {
            Some(f) => Place::model(f.id.clone(), None),
            None => Place::text("Roof"),
        }
    };
    let kitchen = room(&[Kind::Kitchen], 0);
    let bath = room(&[Kind::Bath], 0);
    let stairs = room(&[Kind::Stairs], 1);
    let hall = room(&[Kind::Hall], 0);
    let cellar = room(&[Kind::Storage], 0);
    let top = floor(
        house
            .places()
            .map_or(0, |p| p.floors.len().saturating_sub(1)),
    );

    // devices and who looks after what
    let (boiler, smoke, washer) = house
        .write({
            let (cellar, hall, bath) = (cellar.clone(), hall.clone(), bath.clone());
            move |c, today| {
                let now = Utc::now();
                let fields = |name: &str, kind: &str, maker: &str| DeviceFields {
                    name: Some(name.to_owned()),
                    kind: Some(kind.to_owned()),
                    maker: Some(maker.to_owned()),
                    model: Some("Demo 3000".to_owned()),
                    serial: Some("DEMO-0001".to_owned()),
                    installed: Some(Some(today - Days::days(3 * 365))),
                    notes: Some("Made up for the preview.".to_owned()),
                };
                let boiler = store::add_device(
                    c,
                    &fields("Boiler", "heating", "Example Heat"),
                    &cellar,
                    ROBIN,
                    now,
                )?;
                let smoke = store::add_device(
                    c,
                    &fields("Smoke detector", "safety", "Example Safe"),
                    &hall,
                    ROBIN,
                    now,
                )?;
                let washer = store::add_device(
                    c,
                    &fields("Washing machine", "appliance", "Example Wash"),
                    &bath,
                    ROBIN,
                    now,
                )?;
                store::set_device_state(
                    c,
                    washer.id,
                    DeviceState::Faulty,
                    Some("Leaks when spinning"),
                    KIM,
                    now,
                )?;
                store::add_plan(
                    c,
                    &PlanFields {
                        title: Some("Service the boiler".into()),
                        device_id: Some(Some(boiler.id)),
                        interval_days: Some(365),
                        lead_days: Some(14),
                        next_due: Some(today + Days::days(5)),
                        group: Some(Some("caretakers".into())),
                        priority: Some(Priority::High),
                        notes: Some(
                            "Call the heating company; the key is in the box by the door.".into(),
                        ),
                        ..Default::default()
                    },
                    ROBIN,
                    now,
                    today,
                )?;
                store::add_plan(
                    c,
                    &PlanFields {
                        title: Some("Test the smoke detectors".into()),
                        device_id: Some(Some(smoke.id)),
                        interval_days: Some(90),
                        lead_days: Some(7),
                        next_due: Some(today + Days::days(40)),
                        assignee: Some(Some(SAM.into())),
                        ..Default::default()
                    },
                    ROBIN,
                    now,
                    today,
                )?;
                store::add_responsibility(
                    c,
                    Scope::Kind,
                    "damage",
                    &Who::Group("caretakers".into()),
                    Mode::Notify,
                    now,
                )?;
                store::add_responsibility(
                    c,
                    Scope::Device,
                    &boiler.id.to_string(),
                    &Who::Person(SAM.into()),
                    Mode::Assign,
                    now,
                )?;
                if let Some(id) = &bath.place {
                    store::add_responsibility(
                        c,
                        Scope::Place,
                        id,
                        &Who::Person(ALEX.into()),
                        Mode::Notify,
                        now,
                    )?;
                }
                Ok((boiler.id, smoke.id, washer.id))
            }
        })
        .await?;
    let _ = (boiler, smoke);
    house.raise_due_plans().await?;

    let draft = |title: &str, kind: &str, priority: Priority, place: &Place| Draft {
        title: title.to_owned(),
        kind: Some(kind.to_owned()),
        priority: Some(priority),
        place: place.clone(),
        ..Default::default()
    };
    let leak = house
        .create(
            Draft {
                description: "A puddle every morning; the trap under the sink drips.".into(),
                ..draft("Water under the sink", "damage", Priority::Urgent, &kitchen)
            },
            KIM,
        )
        .await?;
    house
        .change(
            leak.id,
            SAM,
            vec![ItemChange::Comment("I'll look at it tonight.".into())],
        )
        .await?;

    let light = house
        .create(
            draft(
                "Light in the stairwell flickers",
                "fault",
                Priority::Normal,
                &stairs,
            ),
            ALEX,
        )
        .await?;
    house
        .change(
            light.id,
            ALEX,
            vec![
                ItemChange::Assignee(Some(ALEX.into())),
                ItemChange::Comment("Bought a new bulb.".into()),
            ],
        )
        .await?;

    let banister = house
        .create(
            draft("Fix the wobbly banister", "repair", Priority::High, &hall),
            ROBIN,
        )
        .await?;
    house
        .change(
            banister.id,
            ROBIN,
            vec![ItemChange::Due(Some(house.today() - Days::days(2)))],
        )
        .await?;

    let gutter = house
        .create(draft("Clear the gutter", "task", Priority::Low, &top), ALEX)
        .await?;
    house
        .change(gutter.id, SAM, vec![ItemChange::Status(Status::Done)])
        .await?;

    let window = house
        .create(
            draft(
                "Bathroom window does not close",
                "damage",
                Priority::High,
                &bath,
            ),
            KIM,
        )
        .await?;
    house
        .change(
            window.id,
            ROBIN,
            vec![
                ItemChange::Comment("It was only stuck.".into()),
                ItemChange::Status(Status::Closed),
            ],
        )
        .await?;

    house
        .create(
            Draft {
                device_id: Some(washer),
                ..draft("Washing machine leaks", "fault", Priority::Normal, &bath)
            },
            KIM,
        )
        .await?;
    house
        .create(
            draft("Paint the cellar door", "task", Priority::Low, &cellar),
            SAM,
        )
        .await?;
    seed_more(house).await
}

/// A room on the `level`'s floor of one of `kinds` (the `nth` of them), with a point `at` of
/// the way across its bounding box when that lies in it: enough work on every floor to show
/// the plans. Nothing when the model has no such room.
fn place_on(
    house: &House,
    level: i64,
    kinds: &[house_plan::Kind],
    nth: usize,
    at: [f64; 2],
) -> Option<Place> {
    let places = house.places()?;
    let floor = places.floors.iter().find(|f| f.level == level)?;
    let rooms: Vec<_> = places
        .rooms()
        .filter(|r| r.floor == floor.id && kinds.contains(&r.kind) && !r.private)
        .collect();
    let room = rooms.get(nth).or(rooms.first())?;
    let (xs, ys) = (
        room.outline.iter().map(|p| p[0]),
        room.outline.iter().map(|p| p[1]),
    );
    let (x0, x1) = (
        xs.clone().fold(f64::MAX, f64::min),
        xs.fold(f64::MIN, f64::max),
    );
    let (y0, y1) = (
        ys.clone().fold(f64::MAX, f64::min),
        ys.fold(f64::MIN, f64::max),
    );
    let point = [x0 + (x1 - x0) * at[0], y0 + (y1 - y0) * at[1]];
    let point = [
        (point[0] * 100.0).round() / 100.0,
        (point[1] * 100.0).round() / 100.0,
    ];
    Some(Place::model(
        room.id.clone(),
        places.fits(&room.id, point).then_some(point),
    ))
}

/// More made-up work, spread over the floors: what the house view is for.
async fn seed_more(house: &House) -> Result<()> {
    use house_plan::Kind;
    let today = house.today();
    let at = |level, kinds: &[Kind], nth, pt| place_on(house, level, kinds, nth, pt);
    let (
        Some(shop),
        Some(bikes),
        Some(living),
        Some(bath1),
        Some(kitchen2),
        Some(hall2),
        Some(loft),
        Some(store3),
        Some(meter_room),
        Some(hall0),
    ) = (
        at(0, &[Kind::Shop], 0, [0.3, 0.4]),
        at(0, &[Kind::Storage], 1, [0.3, 0.25]),
        at(1, &[Kind::Room], 0, [0.75, 0.3]),
        at(1, &[Kind::Bath], 0, [0.75, 0.25]),
        at(2, &[Kind::Kitchen], 0, [0.6, 0.35]),
        at(2, &[Kind::Hall], 0, [0.3, 0.5]),
        at(3, &[Kind::Storage], 0, [0.35, 0.4]),
        at(3, &[Kind::Room], 2, [0.7, 0.3]),
        at(-1, &[Kind::Storage], 1, [0.25, 0.3]),
        at(0, &[Kind::Hall], 0, [0.15, 0.5]),
    )
    else {
        return Ok(());
    };
    let (meter, fan) = house
        .write({
            let (meter_room, kitchen2, hall0) =
                (meter_room.clone(), kitchen2.clone(), hall0.clone());
            move |c, today| {
                let now = Utc::now();
                let fields = |name: &str, kind: &str| DeviceFields {
                    name: Some(name.to_owned()),
                    kind: Some(kind.to_owned()),
                    maker: Some("Example Works".to_owned()),
                    installed: Some(Some(today - Days::days(6 * 365))),
                    ..Default::default()
                };
                let meter =
                    store::add_device(c, &fields("Water meter", "water"), &meter_room, ROBIN, now)?;
                store::add_device(c, &fields("Fuse box", "electric"), &hall0, ROBIN, now)?;
                let fan = store::add_device(
                    c,
                    &fields("Extractor fan", "ventilation"),
                    &kitchen2,
                    ROBIN,
                    now,
                )?;
                store::set_device_state(
                    c,
                    fan.id,
                    DeviceState::Faulty,
                    Some("Rattles on the highest step"),
                    ALEX,
                    now,
                )?;
                store::add_plan(
                    c,
                    &PlanFields {
                        title: Some("Read the water meter".into()),
                        device_id: Some(Some(meter.id)),
                        interval_days: Some(30),
                        lead_days: Some(3),
                        next_due: Some(today + Days::days(12)),
                        assignee: Some(Some(KIM.into())),
                        ..Default::default()
                    },
                    ROBIN,
                    now,
                    today,
                )?;
                Ok((meter.id, fan.id))
            }
        })
        .await?;
    let _ = meter;
    if let Some(top) = house
        .places()
        .and_then(|p| p.floors.iter().max_by_key(|f| f.level))
        .map(|f| f.id.clone())
    {
        house
            .write(move |c, today| {
                store::add_plan(
                    c,
                    &PlanFields {
                        title: Some("Check the roof windows".into()),
                        place: Some(Some(top)),
                        interval_days: Some(180),
                        lead_days: Some(10),
                        next_due: Some(today - Days::days(3)),
                        group: Some(Some("caretakers".into())),
                        ..Default::default()
                    },
                    ROBIN,
                    Utc::now(),
                    today,
                )?;
                Ok(())
            })
            .await?;
        house.raise_due_plans().await?;
    }

    let item = |title: &str, kind: &str, priority: Priority, place: &Place| Draft {
        title: title.to_owned(),
        kind: Some(kind.to_owned()),
        priority: Some(priority),
        place: place.clone(),
        ..Default::default()
    };
    let lock = house
        .create(
            item("Shop door lock sticks", "repair", Priority::Normal, &shop),
            ALEX,
        )
        .await?;
    house
        .change(
            lock.id,
            SAM,
            vec![ItemChange::Comment(
                "Graphite spray helps for a week, then it is back.".into(),
            )],
        )
        .await?;
    house
        .create(
            item(
                "Light in the bike room is broken",
                "fault",
                Priority::High,
                &bikes,
            ),
            KIM,
        )
        .await?;
    let radiator = house
        .create(
            Draft {
                description: "Stays cold even on 5; the others are warm.".into(),
                ..item("Radiator stays cold", "fault", Priority::High, &living)
            },
            KIM,
        )
        .await?;
    house
        .change(
            radiator.id,
            SAM,
            vec![
                ItemChange::Assignee(Some(SAM.into())),
                ItemChange::Due(Some(today + Days::days(1))),
            ],
        )
        .await?;
    house
        .create(
            item(
                "Mouldy silicone joint in the shower",
                "repair",
                Priority::Low,
                &bath1,
            ),
            ALEX,
        )
        .await?;
    house
        .create(
            Draft {
                device_id: Some(fan),
                ..item(
                    "Extractor fan rattles",
                    "fault",
                    Priority::Normal,
                    &kitchen2,
                )
            },
            ALEX,
        )
        .await?;
    let board = house
        .create(
            item(
                "Loose floorboard by the stairs",
                "damage",
                Priority::Normal,
                &hall2,
            ),
            ROBIN,
        )
        .await?;
    house
        .change(
            board.id,
            ROBIN,
            vec![ItemChange::Due(Some(today - Days::days(4)))],
        )
        .await?;
    let leak = house
        .create(
            Draft {
                description: "Drips onto the drying racks whenever it rains; a bucket is under it."
                    .into(),
                ..item("Roof window leaks", "damage", Priority::Urgent, &loft)
            },
            SAM,
        )
        .await?;
    house
        .change(
            leak.id,
            ROBIN,
            vec![ItemChange::Comment(
                "Roofer is called, he comes on Monday.".into(),
            )],
        )
        .await?;
    let sort = house
        .create(
            item("Sort out the loft storage", "task", Priority::Low, &store3),
            KIM,
        )
        .await?;
    house
        .change(sort.id, KIM, vec![ItemChange::Assignee(Some(KIM.into()))])
        .await?;
    let bell = house
        .create(
            item(
                "Doorbell battery is empty",
                "task",
                Priority::Normal,
                &hall0,
            ),
            KIM,
        )
        .await?;
    house
        .change(bell.id, ALEX, vec![ItemChange::Status(Status::Done)])
        .await?;
    let gate = house
        .create(
            item("Oil the garden gate", "task", Priority::Low, &hall0),
            ALEX,
        )
        .await?;
    house
        .change(gate.id, KIM, vec![ItemChange::Status(Status::Done)])
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ItemFilter;

    #[tokio::test]
    async fn the_preview_has_work_in_every_state() {
        let dir = tempfile::tempdir().unwrap();
        let places = Places::load(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plan-editor/demo/demo-building.json"
        )))
        .unwrap();
        let house = house(Some(places), dir.path()).await.unwrap();
        seed(&house).await.unwrap();
        let (items, devices, plans, responsible) = house
            .read(|c| {
                Ok((
                    store::items(
                        c,
                        &ItemFilter {
                            open: Some(true),
                            ..Default::default()
                        },
                    )?,
                    store::devices(c, false)?,
                    store::plans(c, false)?,
                    store::responsibilities(c)?,
                ))
            })
            .await
            .unwrap();
        for status in Status::ALL {
            assert!(items.iter().any(|i| i.status == *status), "{status:?}");
        }
        assert!(
            items.iter().all(|i| i.place.place.is_some()),
            "every item on the plan"
        );
        let boiler_service = items.iter().find(|i| i.plan_id.is_some()).unwrap();
        assert_eq!(
            boiler_service.group.as_deref(),
            Some("caretakers"),
            "the plan's group"
        );
        assert_eq!((devices.len(), plans.len(), responsible.len()), (6, 4, 3));
        // damage told the caretakers, the bath's person too
        let notices = house.read(store::waiting_notices).await.unwrap();
        assert!(
            notices.iter().any(|(_, user, _)| user == SAM),
            "{notices:?}"
        );
        assert!(args(&["m.json".into(), "--bind".into(), "0.0.0.0:80".into()]).is_err());
        assert!(
            args(&["m.json".into(), "--resident".into()])
                .unwrap()
                .resident
        );
    }
}
