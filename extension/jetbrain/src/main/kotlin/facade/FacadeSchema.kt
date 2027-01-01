package facade

import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.jetbrains.jsonSchema.extension.JsonSchemaFileProvider
import com.jetbrains.jsonSchema.extension.JsonSchemaProviderFactory
import com.jetbrains.jsonSchema.extension.SchemaType

// JB-34. Completes and checks facade.json with the schema that the VS Code extension uses. The IDE loads
// this class only where its JSON plugin is enabled.
class FacadeSchema : JsonSchemaProviderFactory, DumbAware {
    override fun getProviders(project: Project): List<JsonSchemaFileProvider> = listOf(object : JsonSchemaFileProvider {
        override fun isAvailable(file: VirtualFile) = file.name == "facade.json"
        override fun getName() = "Facade Code"
        override fun getSchemaFile() = JsonSchemaProviderFactory.getResourceFile(FacadeSchema::class.java, "/schemas/facade.json")
        override fun getSchemaType() = SchemaType.embeddedSchema
    })
}
