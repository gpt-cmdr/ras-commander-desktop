use super::tests::{agent_call, one_window, open, small_project};
use super::*;
use serde_json::{Value, json};
use std::fs;

fn project(label: &str) -> App {
    let (file, _) = small_project(label);
    let dir = file.parent().unwrap().join("fast-unsteady-runs");
    for name in ["turned", "metric-grid", "two-areas", "shifted", "failure"] {
        let folder = dir.join(name);
        fs::create_dir_all(&folder).unwrap();
        let failed = name == "failure";
        let record = json!({"schema":"test","plan":"p01","input":"M.p01.hdf","engine":"engine",
            "arguments":["--solver","mkl"],"started_unix":1710000000,
            "report":{"version":"9.9.9","engine_report":{"solver":"faer"}},
            "status":if failed{"failed"}else{"written"},
            "message":failed.then_some(r"Flow did not converge in D:\SecretPlace\Copies\example."),
            "output":(!failed).then_some("output.hdf")});
        fs::write(folder.join("run.json"), record.to_string()).unwrap();
        if !failed {
            fs::copy(
                format!("../core/tests/data/{name}.hdf"),
                folder.join("output.hdf"),
            )
            .unwrap();
        } else {
            fs::write(
                folder.join("engine.log"),
                "Step 57\nWater surface did not converge\n",
            )
            .unwrap();
        }
    }
    let mut app = App::new(Settings::default());
    open(&mut app, &file);
    app.set_agent_access(true, &egui::Context::default());
    app
}

fn request(app: &App, args: Value) -> std::thread::JoinHandle<Value> {
    let server = app.agent.server.as_ref().unwrap();
    let (url, token) = (server.url(), server.token().to_owned());
    std::thread::spawn(move || agent_call(&url, &token, "snapshot", &args.to_string()))
}

fn success(reply: Value) -> Value {
    assert_eq!(reply["isError"], false, "{}", reply["content"][0]);
    serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn two_requests_without_a_frame_leave_the_view_alone() {
    let _window = one_window();
    let app = project("snapshot-frame");
    let before = (app.selected, app.map.camera(), app.map.layer_names());
    let a = request(&app, json!({"kind":"map","run":"turned"}));
    let b = request(&app, json!({"kind":"run","run":"failure"}));
    let a = success(a.join().unwrap());
    let b = success(b.join().unwrap());
    assert_ne!(a["number"], b["number"]);
    assert_eq!(
        before,
        (app.selected, app.map.camera(), app.map.layer_names())
    );
    assert_eq!(app.map.tile_sources(), 0);
    let fetched = success(
        request(&app, json!({"kind":"get","number":a["number"]}))
            .join()
            .unwrap(),
    );
    assert_eq!(a, fetched);
    let list = success(request(&app, json!({"kind":"list"})).join().unwrap());
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
}

#[test]
fn depth_colour_place_and_value_agree_with_the_independent_grid() {
    let _window = one_window();
    let app = project("snapshot-grids");
    for name in ["turned", "metric-grid", "two-areas", "shifted", "failure"] {
        let reply = request(&app, json!({"kind":"run","run":name}))
            .join()
            .unwrap();
        let data = success(reply.clone());
        assert_eq!(reply["content"][1]["mimeType"], "image/png");
        let bytes = fs::read(data["picture_file"].as_str().unwrap()).unwrap();
        if let Some(dir) = std::env::var_os("RAS_GUI_TEST_PICTURES") {
            fs::write(
                PathBuf::from(dir).join(format!("snapshot-{name}.png")),
                &bytes,
            )
            .unwrap();
        }
        let text = data["text"].as_str().unwrap();
        for word in ["Small storm", "p01", "faer", "9.9.9"] {
            assert!(text.contains(word), "{text}");
        }
        assert!(!data.to_string().contains("SecretPlace"));
        assert!(!bytes.windows(11).any(|s| s == b"SecretPlace"));
        if name == "failure" {
            assert!(
                text.contains("Flow did not converge") && text.contains("Step 57"),
                "{text}"
            );
            continue;
        }
        assert!(text.contains("Not checked against HEC-RAS on this model"));
        let pic = tiny_skia::Pixmap::decode_png(&bytes).unwrap();
        let expected = fs::read_to_string(format!("../core/tests/data/{name}.csv")).unwrap();
        for (i, line) in expected.lines().enumerate() {
            let v: Vec<f64> = line.split(',').map(|s| s.parse().unwrap()).collect();
            let pixel = pic.pixel(v[0] as u32, v[1] as u32).unwrap();
            for (value, want) in [pixel.red(), pixel.green(), pixel.blue()]
                .into_iter()
                .zip(&v[3..])
            {
                assert!(
                    value.abs_diff(*want as u8) <= 1,
                    "{name} cell {i}: {pixel:?} {line}"
                );
            }
            if v[2] > 0. {
                let args = json!({"kind":"map","run":name,"place":{"area":if i<20{"West"}else{"East"},"cell":i%20}});
                let detail = success(request(&app, args).join().unwrap());
                let value = detail["facts"]["map"]["value"].as_f64().unwrap();
                assert!((value - v[2]).abs() < 1e-7, "{line} {detail}");
            }
        }
    }
}

#[test]
fn unavailable_places_times_and_results_are_refused() {
    let _window = one_window();
    let app = project("snapshot-kinds");
    for args in [
        json!({"kind":"map","run":"failure"}),
        json!({"kind":"map","plan":"p04"}),
        json!({"kind":"map","run":"turned","place":{"cell":999}}),
        json!({"kind":"map","run":"two-areas","place":{"cell":5}}),
        json!({"kind":"map","run":"turned","time":"12:00"}),
        json!({"kind":"table"}),
        json!({"kind":"difference"}),
        json!({"kind":"card"}),
    ] {
        let reply = request(&app, args).join().unwrap();
        assert_eq!(reply["isError"], true, "{}", reply["content"][0]);
    }
    for args in [
        json!({"kind":"map","run":"turned","quantity":"water_surface"}),
        json!({"kind":"map","run":"turned","quantity":"velocity","place":{"face":5,"area":"West"}}),
        json!({"kind":"map","run":"metric-grid","place":{"position":[25,25]}}),
    ] {
        success(request(&app, args).join().unwrap());
    }
}
