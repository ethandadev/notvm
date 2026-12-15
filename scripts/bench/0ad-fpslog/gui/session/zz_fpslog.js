// Benchmark helper: play a replay fast until the game clock reads FORWARD_TO seconds, so that the scene has a base and
// an army to draw, then at normal speed count frames for BENCH_SECONDS of wall time, print the average and quit. Goes in a mod that is loaded after "public"; scripts in gui/session/ are loaded by session.xml.
(function ()
{
	const BENCH_SECONDS = 40;
	const FORWARD_TO = 300;
	const FAST = 30;
	const previousOnTick = onTick;
	let start = 0;
	let frames = 0;
	let last = 0;
	let done = false;
	let forwarded = false;
	let fastSet = false;
	onTick = function ()
	{
		previousOnTick();
		if (done)
			return;
		if (!forwarded)
		{
			if (!g_SimState || g_SimState.timeElapsed / 1000 < FORWARD_TO)
			{
				if (!fastSet) { Engine.SetSimRate(FAST); fastSet = true; }
				return;
			}
			Engine.SetSimRate(1);
			forwarded = true;
			warn("FPSLOG forwarded to " + Math.round(g_SimState.timeElapsed / 1000) + " s of game time");
		}
		const now = Date.now();
		if (!start)
			start = last = now;
		++frames;
		if (now - last >= 5000)
		{
			warn("FPSLOG t=" + Math.round((now - start) / 1000) + "s frames=" + frames + " avg=" + (frames * 1000 / (now - start)).toFixed(2) + " engine_fps=" + Engine.GetFPS());
			last = now;
		}
		if (now - start >= BENCH_SECONDS * 1000)
		{
			warn("FPSLOG RESULT frames=" + frames + " seconds=" + ((now - start) / 1000).toFixed(1) + " average FPS: " + (frames * 1000 / (now - start)).toFixed(2));
			done = true;
			Engine.Exit();
		}
	};
})();
