# Reviewing a change

These checks need judgment, so no automated check replaces them.

1. **Picture.** Look at it close up, far away, and in a small and a large window. Nothing should
   flicker, disappear or be lit from the wrong side.
2. **Speed.** Movement must not depend on the frame rate. Memory and graphics resources should not
   be created again on every frame.
3. **Shader data.** A Rust struct sent to the graphics card must match its struct in the shader,
   field by field.
4. **Failure.** A missing file or an unsupported graphics card should give a clear message.
5. **What was not checked.** Say it in the pull request, for example a platform nobody ran it on.
