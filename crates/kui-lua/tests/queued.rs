use kui_core::channel::{Channel, Column};
use kui_lua::{QueuedValue, install_data, lua_to_value, value_to_lua};
use mlua::Lua;

#[test]
fn cancellation_releases_message_ownership_and_delivery_sees_live_updates() -> mlua::Result<()> {
    let rows = |s: &str| vec![("name".to_string(), Column::strs([s]))];
    let original = Channel::table(rows("first")).unwrap();
    let handle = original.handle();
    let (discard, deliver) = {
        let sender = Lua::new();
        install_data(&sender)?;
        let value = value_to_lua(&sender, &handle)?;
        (
            QueuedValue::from_lua(&value)?,
            QueuedValue::from_lua(&value)?,
        )
    };
    let latest = original.publish(rows("second")).unwrap();
    drop(original);
    {
        let receiver = Lua::new();
        install_data(&receiver)?;
        let value = deliver.into_lua(&receiver)?;
        assert_eq!(lua_to_value(&value)?, latest.handle());
    }
    drop(latest);
    assert!(Channel::resolve(&handle).is_some());
    drop(discard);
    assert!(Channel::resolve(&handle).is_none());
    Ok(())
}
