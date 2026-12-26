import QtQuick
import QtTest

Item {
    id: stage
    width: 400
    height: 300

    Component {
        id: art
        SkinView {
            width: 200
            height: 200
            running: false
            hues: ({ cpu: "#6dbbec", gpu: "#bda1e9", mem: "#52c6c0", net: "#e196c0", eye: "#6dbbec" })
        }
    }

    TestCase {
        name: "SkinView"
        when: windowShown

        function live(view, seconds) {
            for (let t = 0; t < seconds; t += 1 / 30)
                view.advance(1 / 30);
        }

        function test_rests_when_not_running() {
            const view = createTemporaryObject(art, stage);
            const before = view.mood.time;
            wait(300);
            compare(view.mood.time, before);
            view.running = true;
            tryVerify(() => view.mood.time > before);
            view.visible = false;
            const hidden = view.mood.time;
            wait(300);
            compare(view.mood.time, hidden);
        }

        function test_honours_the_frame_limit() {
            const view = createTemporaryObject(art, stage, { maxFps: 20, running: true });
            ticks.target = view.mood;
            ticks.clear();
            wait(1000);
            verify(ticks.count <= 24, ticks.count);
            verify(ticks.count >= 10, ticks.count);
        }

        function test_follows_the_cursor_over_the_window() {
            const view = createTemporaryObject(art, stage);
            mouseMove(stage, 390, 100);
            live(view, 2);
            verify(view.mood.gaze.x > 0.9);
            verify(Math.abs(view.mood.gaze.y) < 0.1);
            mouseMove(stage, 100, 290);
            live(view, 2);
            verify(view.mood.gaze.y < -0.9);
        }

        function test_down_closes_the_eye() {
            const view = createTemporaryObject(art, stage, { level: "down" });
            live(view, 8);
            verify(view.mood.open < 0.01);
            verify(view.mood.life < 0.6);
        }

        function test_alarm_narrows_the_pupil_and_tears_come_late() {
            const calm = createTemporaryObject(art, stage);
            const critical = createTemporaryObject(art, stage, { level: "critical" });
            live(calm, 5);
            live(critical, 5);
            verify(critical.mood.pupil < calm.mood.pupil - 0.1);
            compare(critical.mood.tears, 0);
            live(critical, 100);
            verify(critical.mood.tears > 0.9);
        }

        function test_unknown_numbers_are_an_empty_ring() {
            const view = createTemporaryObject(art, stage, { signals: { load: null, gpu: undefined, memory: "x", flow: 7 } });
            live(view, 5);
            compare(view.mood.levels.x, 0);
            compare(view.mood.levels.y, 0);
            compare(view.mood.levels.z, 0);
            verify(view.mood.levels.w > 0.99);
        }
    }

    SignalSpy {
        id: ticks
        signalName: "timeChanged"
    }
}
