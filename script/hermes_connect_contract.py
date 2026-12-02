"""Qualified Hermes release identity and code contract."""

RELEASE_TAG = 'hermes-connect-v0.3.0'
PUBLISHER = 'github.com/rothcold/rothcold-agent'
RELEASE_WHEEL = 'hermes_rothcold_agent-0.3.0-py3-none-any.whl'
# Review and requalify the pinned Hermes integration surfaces before changing these digests.
HERMES_CONTRACT = {
    'gateway/authz_mixin.py': '1e994d925ad1b3315cee5825dbc0b40a2aa525f514a9dc1a05d6a07c6e4c1fd5',
    'gateway/control_socket.py': '9f9398a8321116c8605cb9d79a8c0c9fce9fdc50fd72fc0b725e56465c91359c',
    'gateway/restart_when_idle.py': 'e5c9681943b7ec638b8ecb351c2642450a6e71a89bd206b5a6f4a335ae3181c2',
    'gateway/run_bootstrap.py': 'a762e8b4ed96a74ec24696a59375e36814b7eabe848bbd253f599d83c256b3f4',
    'gateway/run_plugin_rewire.py': '229178c607cc510048cdb85d007f545e521a87d81752249f47ad209faddb374b',
    'gateway/platforms/_shared.py': '1a0035ea988a79b04f1d0767dc371869b4e2b9fb7b3bc12c9f5bd641647e37ab',
    'hermes_cli/config.py': 'f356ce0175ea466425798f9e206e617958ca85a826b00d0bb05b9fc33d5a761b',
    'hermes_cli/plugins_context.py': '2984a4def458cb1ac4b6f6406861f4dd905a00e4bb11000f3383ffca9136c25f',
    'hermes_constants.py': '310bc95c63a9d2263e4a115232fc39d436be6c1ff9db0a6a2c67e6c926024517',
    'tools/environments/local.py': '3d753f78b79acde5bb41ecf6ddfad9eda8ca312d67730eddc310c6a5baf1b915',
}
