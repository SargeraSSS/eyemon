import QtQuick

QtObject {
    id: mood

    property real time: 0
    property real drift: 0
    property real open: 1
    property real pupil: 0.34
    property real alert: 0
    property real critical: 0
    property real haze: 0
    property real life: 1
    property real tears: 0
    property real shock: 0
    property real breath: 0
    property real jitter: 0
    property real drowse: 0
    property point gaze: Qt.point(0, 0)
    property vector3d turn: Qt.vector3d(0, 0, 0)
    property vector4d levels: Qt.vector4d(0, 0, 0, 0)

    property real spin: 0
    property real sway: 0
    property real criticalFor: 0
    property real blink: 1
    property real blinkIn: 2.5
    property real blinkLength: 0.3
    property real glanceIn: 1.5
    property point glance: Qt.point(0, 0)
    property real startle: 0
    property real lastBurst: 0
    property real stillFor: 99

    function toward(from, to, rate, dt) {
        return to + (from - to) * Math.exp(-rate * dt);
    }

    function signal01(value) {
        return Math.min(Math.max(Number(value) || 0, 0), 1);
    }

    function step(dt, view) {
        const signals = view.signals ?? {};
        const down = view.level === "down";
        const isCritical = view.level === "critical";
        const load = signal01(signals.load);
        const rate = 2.2;

        time += dt;
        drift += dt * (0.15 + 0.7 * load + 0.6 * startle);
        drowse = toward(drowse, signal01(view.sleepy), 0.8, dt);
        alert = toward(alert, view.level === "alert" ? 1 : 0, rate, dt);
        critical = toward(critical, isCritical ? 1 : 0, rate, dt);
        life = toward(life, down ? 0.42 + 0.10 * Math.sin(time * 0.8) : 1 - 0.35 * drowse, 1.4, dt);
        jitter = toward(jitter, signal01(signals.jitter), rate, dt);
        haze = toward(haze, down ? 0 : Math.max(alert * 0.3, critical) * (0.5 + 0.5 * signal01(signals.heat)), rate, dt);
        levels = Qt.vector4d(toward(levels.x, load, 2.5, dt), toward(levels.y, signal01(signals.gpu), 2.5, dt),
            toward(levels.z, signal01(signals.memory), 2.5, dt), toward(levels.w, signal01(signals.flow), 2.5, dt));

        criticalFor = isCritical ? criticalFor + dt : 0;
        tears = toward(tears, criticalFor > 90 ? 1 : 0, 0.6, dt);
        breath = Math.sin(time * (0.9 - 0.4 * drowse + 0.9 * critical));

        const burst = signal01(view.burst);
        if (burst > lastBurst + 0.2) {
            startle = 1;
            shock = 1;
        }
        lastBurst = burst;
        startle = toward(startle, 0, 1.6, dt);
        shock = Math.max(shock - dt / 1.1, 0);

        const wide = 0.33 + 0.07 * load + 0.05 * drowse - 0.09 * alert - 0.15 * critical - 0.14 * startle + 0.008 * breath;
        pupil = toward(pupil, wide, 7, dt);

        blinkIn -= dt;
        if (blinkIn <= 0) {
            blink = 0;
            blinkLength = 0.28 + 0.9 * drowse;
            blinkIn = Math.random() < 0.15 ? 0.45 : 2.5 + 5 * Math.random();
        }
        blink = Math.min(blink + dt / blinkLength, 1);
        const lid = blink < 0.35 ? 1 - blink / 0.35 : (blink - 0.35) / 0.65;
        if (blink < 0.35 && time > 3000)
            time = 0;
        const rest = down ? 0 : (1 - 0.62 * drowse * (0.9 + 0.1 * breath)) * (1 - 0.10 * alert - 0.16 * critical) + 0.10 * startle;
        openRest = toward(openRest, rest, down ? 2.5 : 5, dt);
        open = openRest * lid * lid * (3 - 2 * lid);

        lookAround(dt, view);

        const pace = down ? 0 : (0.35 + 0.9 * load + 3 * startle) * (1 - 0.6 * drowse);
        spinRate = toward(spinRate, pace, 1.5, dt);
        spin = (spin + dt * spinRate) % 6.28318;
        sway += dt * spinRate;
        const facing = spin - 0.45 * Math.sin(2 * spin);
        turn = Qt.vector3d(0.42 * Math.sin(sway * 0.61) - gaze.y * 0.25 + (down ? 0 : 0.05 * jitter * critical * Math.sin(time * 41)),
            facing + gaze.x * 0.3, 0.26 * Math.sin(sway * 0.43 + 1));
    }

    property real openRest: 1
    property real spinRate: 0.35

    function lookAround(dt, view) {
        stillFor += dt;
        const trouble = view.level !== "calm" && (view.focusPoint.x !== 0 || view.focusPoint.y !== 0);
        glanceIn -= dt;
        if (glanceIn <= 0) {
            const far = Math.random() < 0.55 ? 0.75 : 0.12;
            const angle = Math.random() * 6.283;
            glance = Qt.point(Math.cos(angle) * far, Math.sin(angle) * far * 0.6);
            glanceIn = (0.8 + 3.2 * Math.random()) * (1 + 2 * drowse);
        }
        let target = Qt.point(glance.x, glance.y);
        let rate = 13 - 10 * drowse;
        if (trouble)
            target = Qt.point(view.focusPoint.x + glance.x * 0.12, view.focusPoint.y + glance.y * 0.12);
        if (view.pointerInside && (stillFor < 6 || !trouble)) {
            const wander = stillFor < 6 ? 0 : 0.4;
            target = Qt.point(view.pointer.x + glance.x * wander, view.pointer.y + glance.y * wander);
            rate = 9;
        }
        if (view.level === "down")
            target = Qt.point(0, 0);
        gaze = Qt.point(toward(gaze.x, target.x, rate, dt), toward(gaze.y, target.y, rate, dt));
    }
}
