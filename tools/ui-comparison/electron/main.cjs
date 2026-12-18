const {app, BrowserWindow} = require('electron')
app.setPath('userData', process.env.PROBE_PROFILE)
let win
app.whenReady().then(() => {
  win = new BrowserWindow({width:640, height:560, useContentSize:true})
  win.webContents.on('console-message', ({message}) => {
    if (message?.startsWith('sample ')) console.log(message)
  })
  const scene = process.env.SCENE
  const file = ['monitor', 'queue', 'scripts'].includes(scene) ? 'samples.html'
    : scene === 'canvas' ? 'canvas.html' : 'index.html'
  win.loadFile(file, {query:{scene}})
})
app.on('window-all-closed', () => app.quit())
