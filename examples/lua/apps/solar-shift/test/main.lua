local test = require("kui.test")

test.it("launch, steer, pause and resume", function()
  local game = test.start {size={w=960,h=600}}
  test.expect(game:model().phase):to_be("ready")
  game:click(200, 150)
  test.expect(game:model().phase):to_be("play")
  test.advance(200)
  local s = game:model()
  assert(s.t>0 and s.y<.45, "the ship follows the pointer")
  game:click(200, 150)
  test.expect(game:model().phase):to_be("paused")
  local paused = game:model().t
  test.advance(300)
  test.expect(game:model().t):to_be(paused)
  game:resize(720,480)
  game:click(200, 150)
  test.advance(100)
  assert(game:model().t>paused)
  test.expect(game:warnings()):to_equal({})
end)

test.it("collect a crystal, hit a mine and retry", function()
  local game = test.start {size={w=960,h=600}}
  game:click(200, 315)
  for _=1,20 do test.advance(50) end
  test.expect(game:model().score):to_be(1)
  game:click(200,370)
  game:click(200,370)
  for _=1,36 do test.advance(50) end
  test.expect(game:model().phase):to_be("lost")
  game:click(200,315)
  test.expect(game:model().phase):to_be("play")
  test.expect(game:model().score):to_be(0)
  test.expect(game:warnings()):to_equal({})
end)

test.it("a tick moves the ship through update and a paused game ignores it", function()
  local game = test.start {size={w=960,h=600}}
  local tick = {kind="tick",dt=.04,w=960,h=496,scale=496/420,target=.2}
  game:click(200,315)
  game:dispatch(tick)
  local moved = game:model()
  test.expect(moved.t):to_be(tick.dt)
  assert(moved.y<.45 and moved.items[1].x<.34)
  game:click(200,315)
  local paused = game:model()
  game:dispatch(tick)
  test.expect(game:model()):to_equal(paused)
end)

test.it("benchmark steps once per timestamp and matches the held pose", function()
  local size = {w=960,h=600}
  local game = test.start {size=size,args={"--bench","10","360","bulk"}}
  test.expect(game:model().t):to_be(1/120)
  game:advance(0)
  test.expect(game:model().t):to_be(1/120)
  game:frames(2)
  local third = game:model()
  test.expect(third.t):to_be(3/120)
  local pose = test.start {size=size,args={"--pose","10","3","gpu"}}
  test.expect(pose:model()):to_equal(third)
  pose:frames(2)
  test.expect(pose:model()):to_equal(third)
end)
