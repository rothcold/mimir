"""Qualified Hermes release identity and code contract."""

RELEASE_TAG = 'hermes-connect-v0.3.1'
PUBLISHER = 'github.com/rothcold/rothcold-agent'
RELEASE_WHEEL = 'hermes_rothcold_agent-0.3.1-py3-none-any.whl'
# Review and requalify the pinned Hermes integration surfaces before changing these digests.
HERMES_CONTRACT = {
    'cli.py': 'bd0aa5fbc0764bbdc7f55054d0d65ba76bc8e81acca21886e549461a0252469b',
    'gateway/authz_mixin.py': '1e994d925ad1b3315cee5825dbc0b40a2aa525f514a9dc1a05d6a07c6e4c1fd5',
    'gateway/config.py': '2dfdc9d457de4b17db5fac2d19f9494018cb9c08a4efdec5be48db92d7d066ed',
    'gateway/control_socket.py': '9f9398a8321116c8605cb9d79a8c0c9fce9fdc50fd72fc0b725e56465c91359c',
    'gateway/restart_when_idle.py': 'e5c9681943b7ec638b8ecb351c2642450a6e71a89bd206b5a6f4a335ae3181c2',
    'gateway/run.py': '6e8585f22f61d2c70a43bade1c212448ae9388d6a68c47a3a307dbe3833d1d97',
    'gateway/run_api.py': 'f3c0f65027021b043e57b2fb42ec7bf8f6a79d3685753f9abf02aad1acc8fda8',
    'gateway/run_bootstrap.py': 'a762e8b4ed96a74ec24696a59375e36814b7eabe848bbd253f599d83c256b3f4',
    'gateway/run_inbound_hooks.py': '9cad7328d60a9335c856b65039679154558e082d0c9f6c513f1ec78acfe98202',
    'gateway/session_commands.py': 'dbba646d4a23da07aef41dfe1c1c45599b4351153bf913bf3718d99f09388eed',
    'gateway/session_context.py': 'e751b0253af258d4667131342737f588d1bf27578c9f3487f2cd3887d6a7e74a',
    'gateway/session_local.py': '25ea6c5f6c230ba2441f57427b666fc7775c0b6104ac66dd64e990fd19232f33',
    'gateway/session_local_recovery.py': 'a68f765c6a7803c1d5928f17d55d36b1f1aa1222a895609cd224d314f93869b9',
    'gateway/session_setting_commands.py': 'cf939bcd9bceee48b6a2c7ac99fa81d73b3e9aefe161f8c321c4ee2fb9042af6',
    'gateway/session_policy.py': '0da2970eba76f4f692cd0bf53d8da280f877cc9b9d082ab242e60586467abe02',
    'gateway/run_plugin_rewire.py': '229178c607cc510048cdb85d007f545e521a87d81752249f47ad209faddb374b',
    'gateway/owner_identity.py': 'b909cc1119671874c34e3f63af164baef45724492889cd4a8e90406e173bd68f',
    'gateway/platforms/_shared.py': '1a0035ea988a79b04f1d0767dc371869b4e2b9fb7b3bc12c9f5bd641647e37ab',
    'gateway/plugin_messages.py': 'e6597886b00221b03015362c48d814d5841550c7febff3189b78fa1ebe442f89',
    'hermes_cli/config.py': 'f356ce0175ea466425798f9e206e617958ca85a826b00d0bb05b9fc33d5a761b',
    'hermes_cli/plugins_admission.py': 'a31daa6c326c5ba82ace6bcd3a2633db51e9a08768d610c5fce943292f370242',
    'hermes_cli/plugins_auto_update.py': '821b8f6d2c5930de44d6b9d5062183fdbcd068b0d518a26f8f69584197cab577',
    'hermes_cli/plugins_cmd.py': '5f7124b32573efd0622a07b05c6a1b42213e57cbd2326658dbca1d781241630e',
    'hermes_cli/plugins_cmd_git.py': '30c621282c28c562a173022397d28efffa9272d0844e20bf2ec83691740f46df',
    'hermes_cli/plugins_cmd_install.py': 'af1299a8bb6ff85d5daa33d3eb2fcf1078059f01c63a535cceb2f72f7299d1e3',
    'hermes_cli/plugins_cmd_remove.py': 'bdb5cbc176d53c24f95c22ae1e98926b9568eff0486e24ce2d2dae20c9b72c3b',
    'hermes_cli/plugin_command_dispatch.py': '4edddae7ee09357f99b1dd610d90fd3aeb737fe971e98283c5d465b05e3623cc',
    'hermes_cli/plugins_context.py': '2984a4def458cb1ac4b6f6406861f4dd905a00e4bb11000f3383ffca9136c25f',
    'hermes_cli/runtime_state.py': 'f9d14de570770f05050a08d4a2c6a7fa0530caf51fa6230e5a4b750bcb4a6c1b',
    'hermes_constants.py': '310bc95c63a9d2263e4a115232fc39d436be6c1ff9db0a6a2c67e6c926024517',
    'pm/client.py': '9654039faa18d1af27963d87d1f33f3a41777d1d6e4085cc10720da9cff70251',
    'pm/lock.json': 'eb4fcc5aea38d98f26375a4e14c34b1a49992178ad2cb7881e87c139a7e2dd9d',
    'pm/workspace.py': 'fc895ada114c063274bb2b2275911fe1baa280c57fa8ceb9bca4947fe2b6c24a',
    'tui_gateway/methods_tools_plugin_commands.py': 'ea5fd9761300de2ad3dff7022f74c0c6ca94552c4d13fb048f894251a2277536',
    'tools/environments/local.py': '3d753f78b79acde5bb41ecf6ddfad9eda8ca312d67730eddc310c6a5baf1b915',
}
